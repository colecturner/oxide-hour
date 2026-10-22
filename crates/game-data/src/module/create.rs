// Based on EA's CreateModule.h, VeterancyGainCreate.cpp and .h,
// GrantUpgradeCreate.cpp and .h and LockWeaponCreate.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Create module data: what an object does as it is created.
use super::{object_status_into, ModuleRefs};
use crate::ocl::WEAPON_SLOT_NAMES;
use crate::player_template::VETERANCY_NAMES;
use crate::science::{scan_science, ScienceType, SCIENCE_INVALID};
use iron_dunes_formats::ini::{Ini, IniResult};

/// `VeterancyGainCreateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct VeterancyGainCreateModuleData {
    /// An index into [`VETERANCY_NAMES`]; `LEVEL_REGULAR` by default.
    pub starting_level: usize,
    pub science_required: ScienceType,
}

impl Default for VeterancyGainCreateModuleData {
    fn default() -> Self {
        Self {
            starting_level: 0,
            science_required: SCIENCE_INVALID,
        }
    }
}

/// `VeterancyGainCreateModuleData`: `CreateModuleData`'s (empty) table,
/// then its own. `ScienceRequired` is `INI::parseScience`: keyed, then
/// required to exist.
pub(crate) fn veterancy_gain_field(
    ini: &mut Ini<'_>,
    data: &mut VeterancyGainCreateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"StartingLevel" => data.starting_level = ini.parse_index_list(&VETERANCY_NAMES)?,
        b"ScienceRequired" => {
            let token = ini.owned_token()?;
            data.science_required = scan_science(ini, &token, refs.sciences, refs.name_keys)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `GrantUpgradeCreateModuleData`. The upgrade is looked up by name later,
/// not while parsing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GrantUpgradeCreateModuleData {
    pub upgrade_name: Vec<u8>,
    /// Bits indexed by [`crate::weapon::OBJECT_STATUS_NAMES`].
    pub exempt_status: u128,
}

/// `GrantUpgradeCreateModuleData`: `CreateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn grant_upgrade_field(
    ini: &mut Ini<'_>,
    data: &mut GrantUpgradeCreateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"UpgradeToGrant" => data.upgrade_name = ini.ascii_string(),
        b"ExemptStatus" => object_status_into(ini, &mut data.exempt_status)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `LockWeaponCreateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LockWeaponCreateModuleData {
    /// An index into [`WEAPON_SLOT_NAMES`]; `PRIMARY_WEAPON` by default.
    pub slot_to_lock: usize,
}

/// `LockWeaponCreateModuleData`: `CreateModuleData`'s (empty) table, then
/// its own. `INI::parseLookupList` over `TheWeaponSlotTypeNamesLookupList`
/// matches names in any case and stores their slot, as an index list does.
pub(crate) fn lock_weapon_field(
    ini: &mut Ini<'_>,
    data: &mut LockWeaponCreateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"SlotToLock" => data.slot_to_lock = ini.parse_index_list(&WEAPON_SLOT_NAMES)?,
        _ => return Ok(false),
    }
    Ok(true)
}
