// Based on EA's CrateCollide.cpp and .h, CollideModule.h and
// ConvertToCarBombCrateCollide.cpp and .h, VeterancyCrateCollide.cpp and .h,
// ConvertToHijackedVehicleCrateCollide.h, MoneyCrateCollide.h, the
// Sabotage*CrateCollide.h headers, SalvageCrateCollide.h,
// UnitCrateCollide.h and FireWeaponCollide.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Collide module data: crates and what picking them up does, and
//! weapons fired on contact.
use super::update::{upgrade_pair, UpgradePair};
use super::{kind_of, object_status_into, ModuleRefs};
use crate::fields::parse_duration_unsigned_int;
use crate::science::{scan_science, ScienceType, SCIENCE_INVALID};
use oxide_hour_core::name_key::NameKey;
use oxide_hour_formats::ini::{Ini, IniResult};

/// `CrateCollideModuleData`, which `HealCrateCollide` and
/// `ShroudCrateCollide` use as is. The sabotage crates for command
/// centers, fake buildings and superweapons and
/// `ConvertToHijackedVehicleCrateCollide` read only its table too: their
/// data classes add no fields (the hijacker's range of effect has none).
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

data_class! {
    /// `MoneyCrateCollideModuleData`.
    MoneyCrateCollideModuleData, money_crate_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        money_provided: u32 = 0,
        /// `UpgradedBoost = UpgradeType:<name> Boost:<amount>`, each line
        /// adding one.
        upgrade_boost: Vec<UpgradePair> = Vec::new(),
    }
    |ini, data, _refs| {
        b"MoneyProvided" => data.money_provided = ini.parse_unsigned_int()?,
        b"UpgradedBoost" => {
            let pair = upgrade_pair(ini)?;
            data.upgrade_boost.push(pair)
        },
    }
}

data_class! {
    /// `SabotageInternetCenterCrateCollideModuleData`.
    SabotageInternetCenterCrateCollideModuleData, sabotage_internet_center_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        /// `SabotageDuration`, in frames.
        sabotage_frames: u32 = 0,
    }
    |ini, data, _refs| {
        b"SabotageDuration" => data.sabotage_frames = parse_duration_unsigned_int(ini)?,
    }
}

data_class! {
    /// `SabotageMilitaryFactoryCrateCollideModuleData`.
    SabotageMilitaryFactoryCrateCollideModuleData, sabotage_military_factory_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        /// `SabotageDuration`, in frames.
        sabotage_frames: u32 = 0,
    }
    |ini, data, _refs| {
        b"SabotageDuration" => data.sabotage_frames = parse_duration_unsigned_int(ini)?,
    }
}

data_class! {
    /// `SabotagePowerPlantCrateCollideModuleData`.
    SabotagePowerPlantCrateCollideModuleData, sabotage_power_plant_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        /// `SabotagePowerDuration`, in frames.
        power_sabotage_frames: u32 = 0,
    }
    |ini, data, _refs| {
        b"SabotagePowerDuration" => data.power_sabotage_frames = parse_duration_unsigned_int(ini)?,
    }
}

data_class! {
    /// `SabotageSupplyCenterCrateCollideModuleData`.
    SabotageSupplyCenterCrateCollideModuleData, sabotage_supply_center_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        steal_cash_amount: u32 = 0,
    }
    |ini, data, _refs| {
        b"StealCashAmount" => data.steal_cash_amount = ini.parse_unsigned_int()?,
    }
}

data_class! {
    /// `SabotageSupplyDropzoneCrateCollideModuleData`.
    SabotageSupplyDropzoneCrateCollideModuleData, sabotage_supply_dropzone_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        steal_cash_amount: u32 = 0,
    }
    |ini, data, _refs| {
        b"StealCashAmount" => data.steal_cash_amount = ini.parse_unsigned_int()?,
    }
}

data_class! {
    /// `SalvageCrateCollideModuleData`. Chances are fractions.
    SalvageCrateCollideModuleData, salvage_crate_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        weapon_chance: f32 = 1.0,
        level_chance: f32 = 0.25,
        money_chance: f32 = 0.75,
        /// `MinMoney`.
        minimum_money: i32 = 25,
        /// `MaxMoney`.
        maximum_money: i32 = 75,
    }
    |ini, data, _refs| {
        b"WeaponChance" => data.weapon_chance = ini.parse_percent_to_real()?,
        b"LevelChance" => data.level_chance = ini.parse_percent_to_real()?,
        b"MoneyChance" => data.money_chance = ini.parse_percent_to_real()?,
        b"MinMoney" => data.minimum_money = ini.parse_int()?,
        b"MaxMoney" => data.maximum_money = ini.parse_int()?,
    }
}

data_class! {
    /// `UnitCrateCollideModuleData`.
    UnitCrateCollideModuleData, unit_crate_field: crate_collide: CrateCollideModuleData = crate_collide_field {
        unit_count: u32 = 0,
        /// `UnitName`, kept as written.
        unit_type: Vec<u8> = Vec::new(),
    }
    |ini, data, _refs| {
        b"UnitCount" => data.unit_count = ini.parse_unsigned_int()?,
        b"UnitName" => data.unit_type = ini.ascii_string(),
    }
}

/// `FireWeaponCollideModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FireWeaponCollideModuleData {
    /// `CollideWeapon`: a weapon name key; `None` when not found.
    pub collide_weapon: Option<NameKey>,
    /// Bits indexed by [`crate::weapon::OBJECT_STATUS_NAMES`].
    pub required_status: u128,
    pub forbidden_status: u128,
    pub fire_once: bool,
}

/// `FireWeaponCollideModuleData`: `CollideModuleData`'s (empty) table,
/// then its own.
pub(crate) fn fire_weapon_collide_field(
    ini: &mut Ini<'_>,
    data: &mut FireWeaponCollideModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"CollideWeapon" => data.collide_weapon = refs.weapon(ini)?,
        b"FireOnce" => data.fire_once = ini.parse_bool()?,
        b"RequiredStatus" => object_status_into(ini, &mut data.required_status)?,
        b"ForbiddenStatus" => object_status_into(ini, &mut data.forbidden_status)?,
        _ => return Ok(false),
    }
    Ok(true)
}
