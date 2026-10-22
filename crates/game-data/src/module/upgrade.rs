// Based on EA's UpgradeModule.h, BodyModule.h (TheMaxHealthChangeTypeNames),
// BitFlagsIO.h, ActiveShroudUpgrade.cpp, CommandSetUpgrade.cpp and .h,
// CostModifierUpgrade.cpp, ExperienceScalarUpgrade.cpp,
// GrantScienceUpgrade.cpp and .h, MaxHealthUpgrade.cpp,
// ModelConditionUpgrade.cpp, ObjectCreationUpgrade.cpp, RadarUpgrade.cpp
// and .h, ReplaceObjectUpgrade.cpp and .h, StatusBitsUpgrade.cpp and .h,
// SubObjectsUpgrade.cpp and .h and UnpauseSpecialPowerUpgrade.cpp; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Upgrade module data: what an object does when an upgrade completes.
use super::{kind_of, upgrade_mux_field, ModuleRefs, UpgradeMuxData, MODEL_CONDITION_NAMES};
use crate::fields::parse_bit_flags;
use crate::weapon::OBJECT_STATUS_NAMES;
use iron_dunes_core::name_key::NameKey;
use iron_dunes_formats::ini::{Ini, IniResult, SEPS};

/// `TheMaxHealthChangeTypeNames`. The original list has no terminating
/// null, so an unknown name reads past it; the port reports invalid data.
pub const MAX_HEALTH_CHANGE_TYPE_NAMES: [&str; 3] = [
    "SAME_CURRENTHEALTH",
    "PRESERVE_RATIO",
    "ADD_CURRENT_HEALTH_TOO",
];

/// `UpgradeModuleData`, which `ArmorUpgrade`, `LocomotorSetUpgrade`,
/// `PassengersFireUpgrade`, `PowerPlantUpgrade`, `StealthUpgrade`,
/// `WeaponBonusUpgrade` and `WeaponSetUpgrade` read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpgradeModuleData {
    pub upgrade_mux: UpgradeMuxData,
}

/// `UpgradeModuleData`: `ModuleData`'s (empty) table, then
/// `UpgradeMuxData`'s.
pub(crate) fn upgrade_field(
    ini: &mut Ini<'_>,
    data: &mut UpgradeModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field)
}

/// `INI::parseAsciiStringVectorAppend`: the rest of the line's tokens,
/// added to the list.
fn append_names(ini: &mut Ini<'_>, list: &mut Vec<Vec<u8>>) {
    while let Some(token) = ini.token_or_none(SEPS) {
        list.push(token.to_vec());
    }
}

data_class! {
    /// `ActiveShroudUpgradeModuleData`.
    ActiveShroudUpgradeModuleData, active_shroud_field: upgrade: UpgradeModuleData = upgrade_field {
        new_shroud_range: f32 = 0.0,
    }
    |ini, data, _refs| {
        b"NewShroudRange" => data.new_shroud_range = ini.parse_real()?,
    }
}

data_class! {
    /// `CommandSetUpgradeModuleData`.
    CommandSetUpgradeModuleData, command_set_field: upgrade: UpgradeModuleData = upgrade_field {
        new_command_set: Vec<u8> = Vec::new(),
        new_command_set_alt: Vec<u8> = Vec::new(),
        trigger_alt: Vec<u8> = b"none".to_vec(),
    }
    |ini, data, _refs| {
        b"CommandSet" => data.new_command_set = ini.ascii_string(),
        b"CommandSetAlt" => data.new_command_set_alt = ini.ascii_string(),
        b"TriggerAlt" => data.trigger_alt = ini.ascii_string(),
    }
}

data_class! {
    /// `CostModifierUpgradeModuleData`.
    CostModifierUpgradeModuleData, cost_modifier_field: upgrade: UpgradeModuleData = upgrade_field {
        /// Bits indexed by [`crate::thing::KIND_OF_NAMES`].
        kind_of: u128 = 0,
        percentage: f32 = 0.0,
    }
    |ini, data, _refs| {
        b"EffectKindOf" => kind_of(ini, &mut data.kind_of)?,
        b"Percentage" => data.percentage = ini.parse_percent_to_real()?,
    }
}

data_class! {
    /// `ExperienceScalarUpgradeModuleData`.
    ExperienceScalarUpgradeModuleData, experience_scalar_field: upgrade: UpgradeModuleData = upgrade_field {
        add_xp_scalar: f32 = 0.0,
    }
    |ini, data, _refs| {
        b"AddXPScalar" => data.add_xp_scalar = ini.parse_real()?,
    }
}

data_class! {
    /// `GrantScienceUpgradeModuleData`. The science is looked up by name
    /// later, not while parsing.
    GrantScienceUpgradeModuleData, grant_science_field: upgrade: UpgradeModuleData = upgrade_field {
        grant_science_name: Vec<u8> = Vec::new(),
    }
    |ini, data, _refs| {
        b"GrantScience" => data.grant_science_name = ini.ascii_string(),
    }
}

data_class! {
    /// `MaxHealthUpgradeModuleData`.
    MaxHealthUpgradeModuleData, max_health_field: upgrade: UpgradeModuleData = upgrade_field {
        add_max_health: f32 = 0.0,
        /// An index into [`MAX_HEALTH_CHANGE_TYPE_NAMES`].
        change_type: usize = 0,
    }
    |ini, data, _refs| {
        b"AddMaxHealth" => data.add_max_health = ini.parse_real()?,
        b"ChangeType" => data.change_type = ini.parse_index_list(&MAX_HEALTH_CHANGE_TYPE_NAMES)?,
    }
}

data_class! {
    /// `ModelConditionUpgradeModuleData`.
    ModelConditionUpgradeModuleData, model_condition_field: upgrade: UpgradeModuleData = upgrade_field {
        /// An index into [`MODEL_CONDITION_NAMES`]; `None` is
        /// `MODELCONDITION_INVALID`.
        condition_flag: Option<usize> = None,
    }
    |ini, data, _refs| {
        // `ModelConditionFlags::parseSingleBitFromINI`.
        b"ConditionFlag" => {
            data.condition_flag = Some(ini.parse_index_list(&MODEL_CONDITION_NAMES)?)
        },
    }
}

data_class! {
    /// `ObjectCreationUpgradeModuleData`.
    ObjectCreationUpgradeModuleData, object_creation_field: upgrade: UpgradeModuleData = upgrade_field {
        ocl: Option<NameKey> = None,
    }
    |ini, data, refs| {
        b"UpgradeObject" => data.ocl = refs.ocl(ini)?,
    }
}

data_class! {
    /// `RadarUpgradeModuleData`.
    RadarUpgradeModuleData, radar_field: upgrade: UpgradeModuleData = upgrade_field {
        is_disable_proof: bool = false,
    }
    |ini, data, _refs| {
        b"DisableProof" => data.is_disable_proof = ini.parse_bool()?,
    }
}

data_class! {
    /// `ReplaceObjectUpgradeModuleData`.
    ReplaceObjectUpgradeModuleData, replace_object_field: upgrade: UpgradeModuleData = upgrade_field {
        replace_object_name: Vec<u8> = Vec::new(),
    }
    |ini, data, _refs| {
        b"ReplaceObject" => data.replace_object_name = ini.ascii_string(),
    }
}

data_class! {
    /// `StatusBitsUpgradeModuleData`.
    StatusBitsUpgradeModuleData, status_bits_field: upgrade: UpgradeModuleData = upgrade_field {
        /// Bits indexed by [`OBJECT_STATUS_NAMES`].
        status_to_set: u128 = 0,
        status_to_clear: u128 = 0,
    }
    |ini, data, _refs| {
        b"StatusToSet" => parse_bit_flags(ini, &OBJECT_STATUS_NAMES, &mut data.status_to_set)?,
        b"StatusToClear" => {
            parse_bit_flags(ini, &OBJECT_STATUS_NAMES, &mut data.status_to_clear)?
        },
    }
}

data_class! {
    /// `SubObjectsUpgradeModuleData`.
    SubObjectsUpgradeModuleData, sub_objects_field: upgrade: UpgradeModuleData = upgrade_field {
        show_sub_object_names: Vec<Vec<u8>> = Vec::new(),
        hide_sub_object_names: Vec<Vec<u8>> = Vec::new(),
    }
    |ini, data, _refs| {
        b"ShowSubObjects" => append_names(ini, &mut data.show_sub_object_names),
        b"HideSubObjects" => append_names(ini, &mut data.hide_sub_object_names),
    }
}

data_class! {
    /// `UnpauseSpecialPowerUpgradeModuleData`.
    UnpauseSpecialPowerUpgradeModuleData, unpause_special_power_field: upgrade: UpgradeModuleData = upgrade_field {
        /// Looked up by exact name; a name not found is nothing.
        special_power: Option<Vec<u8>> = None,
    }
    |ini, data, refs| {
        // `INI::parseSpecialPowerTemplate`.
        b"SpecialPowerTemplate" => {
            let name = ini.token(SEPS)?;
            data.special_power = refs.special_powers.find(name).map(|power| power.name.clone());
        },
    }
}
