// Based on EA's CrateCollide.cpp and .h, CollideModule.h and
// ConvertToCarBombCrateCollide.cpp and .h and VeterancyCrateCollide.cpp and
// .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Collide module data: crates and what picking them up does.
use super::{kind_of, ModuleRefs};
use crate::science::{scan_science, ScienceType, SCIENCE_INVALID};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_formats::ini::{Ini, IniResult};

/// `CrateCollideModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct CrateCollideModuleData {
    /// `RequiredKindOf`: bits indexed by [`crate::thing::KIND_OF_NAMES`].
    pub kind_of: u128,
    /// `ForbiddenKindOf`.
    pub kind_of_not: u128,
    pub is_forbid_owner_player: bool,
    pub is_building_pickup: bool,
    /// `HumanOnly`.
    pub is_human_only_pickup: bool,
    pub pickup_science: ScienceType,
    /// An FX list name key; `None` when not found.
    pub execute_fx: Option<NameKey>,
    /// `ExecuteAnimation`: an `Anim2D` name, kept as written.
    pub execution_animation_template: Vec<u8>,
    /// `ExecuteAnimationTime`, in seconds.
    pub execute_animation_display_time_in_seconds: f32,
    /// `ExecuteAnimationZRise`, per second.
    pub execute_animation_z_rise_per_second: f32,
    pub execute_animation_fades: bool,
}

impl Default for CrateCollideModuleData {
    fn default() -> Self {
        Self {
            kind_of: 0,
            kind_of_not: 0,
            is_forbid_owner_player: false,
            is_building_pickup: false,
            is_human_only_pickup: false,
            pickup_science: SCIENCE_INVALID,
            execute_fx: None,
            execution_animation_template: Vec::new(),
            execute_animation_display_time_in_seconds: 0.0,
            execute_animation_z_rise_per_second: 0.0,
            execute_animation_fades: true,
        }
    }
}

/// `CrateCollideModuleData`: `ModuleData`'s (empty) table, then its own.
/// EA's table; the community tree adds `AllowMultiPickup`, which retail
/// data does not use.
pub(crate) fn crate_collide_field(
    ini: &mut Ini<'_>,
    data: &mut CrateCollideModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"RequiredKindOf" => kind_of(ini, &mut data.kind_of)?,
        b"ForbiddenKindOf" => kind_of(ini, &mut data.kind_of_not)?,
        b"ForbidOwnerPlayer" => data.is_forbid_owner_player = ini.parse_bool()?,
        b"BuildingPickup" => data.is_building_pickup = ini.parse_bool()?,
        b"HumanOnly" => data.is_human_only_pickup = ini.parse_bool()?,
        b"PickupScience" => {
            // `INI::parseScience`.
            let token = ini.owned_token()?;
            data.pickup_science = scan_science(ini, &token, refs.sciences, refs.name_keys)?
        }
        b"ExecuteFX" => data.execute_fx = refs.fx_list(ini)?,
        b"ExecuteAnimation" => data.execution_animation_template = ini.ascii_string(),
        b"ExecuteAnimationTime" => {
            data.execute_animation_display_time_in_seconds = ini.parse_real()?
        }
        b"ExecuteAnimationZRise" => data.execute_animation_z_rise_per_second = ini.parse_real()?,
        b"ExecuteAnimationFades" => data.execute_animation_fades = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

data_class! {
    /// `ConvertToCarBombCrateCollideModuleData`.
    ConvertToCarBombCrateCollideModuleData, convert_to_car_bomb_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        /// Never read.
        range_of_effect: u32 = 0,
        /// An FX list name key; `None` when not found.
        fx_list: Option<NameKey> = None,
    }
    |ini, data, refs| {
        b"FXList" => data.fx_list = refs.fx_list(ini)?,
    }
}

data_class! {
    /// `VeterancyCrateCollideModuleData`.
    VeterancyCrateCollideModuleData, veterancy_crate_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        /// `EffectRange`.
        range_of_effect: u32 = 0,
        adds_owner_veterancy: bool = false,
        is_pilot: bool = false,
    }
    |ini, data, _refs| {
        b"EffectRange" => data.range_of_effect = ini.parse_unsigned_int()?,
        b"AddsOwnerVeterancy" => data.adds_owner_veterancy = ini.parse_bool()?,
        b"IsPilot" => data.is_pilot = ini.parse_bool()?,
    }
}
