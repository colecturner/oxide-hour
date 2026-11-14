// Based on EA's UpgradeModule.cpp and each upgrade class's xfer
// (ActiveShroudUpgrade.cpp, ArmorUpgrade.cpp, CommandSetUpgrade.cpp,
// CostModifierUpgrade.cpp, ExperienceScalarUpgrade.cpp,
// GrantScienceUpgrade.cpp, LocomotorSetUpgrade.cpp, MaxHealthUpgrade.cpp,
// ModelConditionUpgrade.cpp, ObjectCreationUpgrade.cpp,
// PassengersFireUpgrade.cpp, PowerPlantUpgrade.cpp, RadarUpgrade.cpp,
// ReplaceObjectUpgrade.cpp, StatusBitsUpgrade.cpp, StealthUpgrade.cpp,
// SubObjectsUpgrade.cpp, UnpauseSpecialPowerUpgrade.cpp,
// WeaponBonusUpgrade.cpp and WeaponSetUpgrade.cpp); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The upgrade modules, `UpgradeModule`'s classes.
use super::{upgrade_module, ModuleXfer, ModuleXferArgs};
use crate::object_xfer::version;
use iron_dunes_core::xfer::Xfer;
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        // Each class's own `xfer` adds only its version 1 to
        // `UpgradeModule::xfer`: ActiveShroudUpgrade.cpp:108,
        // ArmorUpgrade.cpp:123, CommandSetUpgrade.cpp:121,
        // CostModifierUpgrade.cpp:191, ExperienceScalarUpgrade.cpp:105,
        // GrantScienceUpgrade.cpp:122, LocomotorSetUpgrade.cpp:75,
        // MaxHealthUpgrade.cpp:110, ModelConditionUpgrade.cpp:97,
        // ObjectCreationUpgrade.cpp:117, PassengersFireUpgrade.cpp:84,
        // PowerPlantUpgrade.cpp:146, RadarUpgrade.cpp:161,
        // ReplaceObjectUpgrade.cpp:127, StatusBitsUpgrade.cpp:126,
        // StealthUpgrade.cpp:84, SubObjectsUpgrade.cpp:146,
        // UnpauseSpecialPowerUpgrade.cpp:112, WeaponBonusUpgrade.cpp:111
        // and WeaponSetUpgrade.cpp:75. None keeps state beyond the mux's
        // `m_upgradeExecuted`; the port leaves their module state
        // `Unported`, with nothing more to carry.
        b"ActiveShroudUpgrade"
        | b"ArmorUpgrade"
        | b"CommandSetUpgrade"
        | b"CostModifierUpgrade"
        | b"ExperienceScalarUpgrade"
        | b"GrantScienceUpgrade"
        | b"LocomotorSetUpgrade"
        | b"MaxHealthUpgrade"
        | b"ModelConditionUpgrade"
        | b"ObjectCreationUpgrade"
        | b"PassengersFireUpgrade"
        | b"PowerPlantUpgrade"
        | b"RadarUpgrade"
        | b"ReplaceObjectUpgrade"
        | b"StatusBitsUpgrade"
        | b"StealthUpgrade"
        | b"SubObjectsUpgrade"
        | b"UnpauseSpecialPowerUpgrade"
        | b"WeaponBonusUpgrade"
        | b"WeaponSetUpgrade" => ModuleXfer::retail(plain_upgrade),
        _ => return None,
    })
}

/// An upgrade class whose own `xfer` adds only its version, then
/// `UpgradeModule::xfer` (UpgradeModule.cpp:58).
fn plain_upgrade(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    upgrade_module(xfer, args)
}
