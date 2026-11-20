// Based on EA's SpecialPowerModule.cpp and .h, BaikonurLaunchPower.cpp and
// .h, CashHackSpecialPower.cpp and .h, DefectorSpecialPower.cpp and .h,
// OCLSpecialPower.cpp and .h, FireWeaponPower.cpp and .h, SpecialAbility.h,
// SpyVisionSpecialPower.cpp and .h, CashBountyPower.cpp and .h and
// CleanupAreaPower.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Special power module data: what an object does when a power is used.
use super::ModuleRefs;
use crate::fields::{parse_audio_event_rts, parse_duration_unsigned_int};
use crate::science::{scan_science, ScienceType};
use oxide_hour_core::name_key::NameKey;
use oxide_hour_formats::ini::{Ini, IniResult};

/// `TheOCLCreateLocTypeNames`, in `OCLCreateLocType` order.
pub const OCL_CREATE_LOC_NAMES: [&str; 6] = [
    "CREATE_AT_EDGE_NEAR_SOURCE",
    "CREATE_AT_EDGE_NEAR_TARGET",
    "CREATE_AT_LOCATION",
    "USE_OWNER_OBJECT",
    "CREATE_ABOVE_LOCATION",
    "CREATE_AT_EDGE_FARTHEST_FROM_TARGET",
];

/// `SpecialPowerModuleData`, which `SpecialAbility` also reads: its data
/// class declares no table of its own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpecialPowerModuleData {
    /// Looked up by exact name; a name not found is nothing.
    pub special_power: Option<Vec<u8>>,
    /// An audio event name, kept as written.
    pub initiate_sound: Vec<u8>,
    pub update_module_starts_attack: bool,
    pub starts_paused: bool,
    pub scripted_special_power_only: bool,
}

/// `SpecialPowerModuleData`: `BehaviorModuleData`'s (empty) table, then its
/// own. EA's table; the community tree adds `StartsReady`, which retail
/// data does not use.
pub(crate) fn special_power_field(
    ini: &mut Ini<'_>,
    data: &mut SpecialPowerModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"SpecialPowerTemplate" => data.special_power = refs.special_power(ini)?,
        b"UpdateModuleStartsAttack" => data.update_module_starts_attack = ini.parse_bool()?,
        b"StartsPaused" => data.starts_paused = ini.parse_bool()?,
        b"InitiateSound" => parse_audio_event_rts(ini, &mut data.initiate_sound)?,
        b"ScriptedSpecialPowerOnly" => data.scripted_special_power_only = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `INI::parseScience`: the name is keyed, then must name a science.
fn science(ini: &mut Ini<'_>, refs: &mut ModuleRefs<'_>) -> IniResult<ScienceType> {
    let token = ini.owned_token()?;
    scan_science(ini, &token, refs.sciences, refs.name_keys)
}

data_class! {
    /// `BaikonurLaunchPowerModuleData`.
    BaikonurLaunchPowerModuleData, baikonur_launch_field: power: SpecialPowerModuleData = special_power_field {
        detonation_object: Vec<u8> = Vec::new(),
    }
    |ini, data, _refs| {
        b"DetonationObject" => data.detonation_object = ini.ascii_string(),
    }
}

/// `CashHackSpecialPowerModuleData::Upgrades`.
#[derive(Debug, Clone, PartialEq)]
pub struct CashHackUpgrade {
    pub science: ScienceType,
    pub amount_to_steal: i32,
}

data_class! {
    /// `CashHackSpecialPowerModuleData`.
    CashHackSpecialPowerModuleData, cash_hack_field: power: SpecialPowerModuleData = special_power_field {
        /// `UpgradeMoneyAmount = <science> <amount>`, each line adding one.
        upgrades: Vec<CashHackUpgrade> = Vec::new(),
        default_amount_to_steal: i32 = 0,
    }
    |ini, data, refs| {
        b"UpgradeMoneyAmount" => {
            let science = science(ini, refs)?;
            let amount_to_steal = ini.parse_int()?;
            data.upgrades.push(CashHackUpgrade { science, amount_to_steal })
        },
        b"MoneyAmount" => data.default_amount_to_steal = ini.parse_int()?,
    }
}

data_class! {
    /// `DefectorSpecialPowerModuleData`.
    DefectorSpecialPowerModuleData, defector_field: power: SpecialPowerModuleData = special_power_field {
        fat_cursor_radius: f32 = 0.0,
    }
    |ini, data, _refs| {
        b"FatCursorRadius" => data.fat_cursor_radius = ini.parse_real()?,
    }
}

/// `OCLSpecialPowerModuleData::Upgrades`.
#[derive(Debug, Clone, PartialEq)]
pub struct OclUpgrade {
    pub science: ScienceType,
    /// An object creation list name key; `None` when not found.
    pub ocl: Option<NameKey>,
}

data_class! {
    /// `OCLSpecialPowerModuleData`.
    OclSpecialPowerModuleData, ocl_special_power_field: power: SpecialPowerModuleData = special_power_field {
        /// `UpgradeOCL = <science> <list>`, each line adding one.
        upgrade_ocl: Vec<OclUpgrade> = Vec::new(),
        default_ocl: Option<NameKey> = None,
        /// An index into [`OCL_CREATE_LOC_NAMES`].
        create_loc: usize = 0,
        is_ocl_adjust_position_to_passable: bool = false,
        reference_thing_name: Vec<u8> = Vec::new(),
    }
    |ini, data, refs| {
        b"UpgradeOCL" => {
            let science = science(ini, refs)?;
            let ocl = refs.ocl(ini)?;
            data.upgrade_ocl.push(OclUpgrade { science, ocl })
        },
        b"OCL" => data.default_ocl = refs.ocl(ini)?,
        b"CreateLocation" => data.create_loc = ini.parse_index_list(&OCL_CREATE_LOC_NAMES)?,
        b"ReferenceObject" => data.reference_thing_name = ini.ascii_string(),
        b"OCLAdjustPositionToPassable" => data.is_ocl_adjust_position_to_passable = ini.parse_bool()?,
    }
}

data_class! {
    /// `FireWeaponPowerModuleData`.
    FireWeaponPowerModuleData, fire_weapon_power_field: power: SpecialPowerModuleData = special_power_field {
        max_shots_to_fire: u32 = 1,
    }
    |ini, data, _refs| {
        b"MaxShotsToFire" => data.max_shots_to_fire = ini.parse_unsigned_int()?,
    }
}

data_class! {
    /// `SpyVisionSpecialPowerModuleData`, in frames.
    SpyVisionSpecialPowerModuleData, spy_vision_field: power: SpecialPowerModuleData = special_power_field {
        base_duration: u32 = 0,
        bonus_duration_per_captured: u32 = 0,
        max_duration: u32 = 0,
    }
    |ini, data, _refs| {
        b"BaseDuration" => data.base_duration = parse_duration_unsigned_int(ini)?,
        b"BonusDurationPerCaptured" => {
            data.bonus_duration_per_captured = parse_duration_unsigned_int(ini)?
        },
        b"MaxDuration" => data.max_duration = parse_duration_unsigned_int(ini)?,
    }
}

data_class! {
    /// `CashBountyPowerModuleData`. Its `UpgradeBounty` field is compiled
    /// out (`NOT_IN_USE`).
    CashBountyPowerModuleData, cash_bounty_field: power: SpecialPowerModuleData = special_power_field {
        default_bounty: f32 = 0.0,
    }
    |ini, data, _refs| {
        b"Bounty" => data.default_bounty = ini.parse_percent_to_real()?,
    }
}

data_class! {
    /// `CleanupAreaPowerModuleData`.
    CleanupAreaPowerModuleData, cleanup_area_field: power: SpecialPowerModuleData = special_power_field {
        cleanup_move_range: f32 = 0.0,
    }
    |ini, data, _refs| {
        b"MaxMoveDistanceFromLocation" => data.cleanup_move_range = ini.parse_real()?,
    }
}
