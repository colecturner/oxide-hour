// Based on EA's FireWeaponCollide.cpp, SquishCollide.cpp and, in
// CrateCollide/, CrateCollide.cpp and each crate collide's .cpp (each
// class's xfer), in Source/GameLogic/Object/Collide/; see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `Collide` directory's module classes' `xfer`s.
use super::{collide_module, ModuleXfer, ModuleXferArgs};
use crate::module::ModuleState;
use crate::object_xfer::{invalid, version};
use crate::weapon::Weapon;
use oxide_hour_core::xfer::{Xfer, XferMode};
use oxide_hour_data::module::ModuleData;
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"SquishCollide" => ModuleXfer::retail(squish_collide),
        b"ConvertToCarBombCrateCollide"
        | b"ConvertToHijackedVehicleCrateCollide"
        | b"HealCrateCollide"
        | b"MoneyCrateCollide"
        | b"SabotageCommandCenterCrateCollide"
        | b"SabotageFakeBuildingCrateCollide"
        | b"SabotageInternetCenterCrateCollide"
        | b"SabotageMilitaryFactoryCrateCollide"
        | b"SabotagePowerPlantCrateCollide"
        | b"SabotageSuperweaponCrateCollide"
        | b"SabotageSupplyCenterCrateCollide"
        | b"SabotageSupplyDropzoneCrateCollide"
        | b"SalvageCrateCollide"
        | b"ShroudCrateCollide"
        | b"UnitCrateCollide"
        | b"VeterancyCrateCollide" => ModuleXfer::retail(crate_collide_class),
        b"FireWeaponCollide" => {
            ModuleXfer::with_extras(fire_weapon_collide, fire_weapon_collide_extras)
        }
        _ => return None,
    })
}

/// `SquishCollide::xfer` version 1 (`SquishCollide.cpp:153`): the collide
/// module alone.
fn squish_collide(xfer: &mut dyn Xfer, _args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    collide_module(xfer)
}

/// `CrateCollide::xfer` version 1 (`CrateCollide/CrateCollide.cpp:262`):
/// the collide module alone.
fn crate_collide(xfer: &mut dyn Xfer) -> io::Result<()> {
    version(xfer, 1)?;
    collide_module(xfer)
}

/// A crate collide whose own `xfer` adds only its version (version 1 each)
/// to `CrateCollide::xfer`, in `CrateCollide/`:
/// `ConvertToCarBombCrateCollide` (`ConvertToCarBombCrateCollide.cpp:178`),
/// `ConvertToHijackedVehicleCrateCollide`
/// (`ConvertToHijackedVehicleCrateCollide.cpp:277`), `HealCrateCollide`
/// (`HealCrateCollide.cpp:83`), `MoneyCrateCollide`
/// (`MoneyCrateCollide.cpp:113`), `SabotageCommandCenterCrateCollide`
/// (`SabotageCommandCenterCrateCollide.cpp:171`),
/// `SabotageFakeBuildingCrateCollide` (`SabotageFakeBuilding.cpp:166`),
/// `SabotageInternetCenterCrateCollide`
/// (`SabotageInternetCenterCrateCollide.cpp:209`),
/// `SabotageMilitaryFactoryCrateCollide`
/// (`SabotageMilitaryFactoryCrateCollide.cpp:166`),
/// `SabotagePowerPlantCrateCollide`
/// (`SabotagePowerPlantCrateCollide.cpp:168`),
/// `SabotageSuperweaponCrateCollide`
/// (`SabotageSuperweaponCrateCollide.cpp:171`),
/// `SabotageSupplyCenterCrateCollide`
/// (`SabotageSupplyCenterCrateCollide.cpp:199`),
/// `SabotageSupplyDropzoneCrateCollide`
/// (`SabotageSupplyDropzoneCrateCollide.cpp:210`), `SalvageCrateCollide`
/// (`SalvageCrateCollide.cpp:278`), `ShroudCrateCollide`
/// (`ShroudCrateCollide.cpp:83`), `UnitCrateCollide`
/// (`UnitCrateCollide.cpp:110`) and `VeterancyCrateCollide`
/// (`VeterancyCrateCollide.cpp:188`).
fn crate_collide_class(xfer: &mut dyn Xfer, _args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    crate_collide(xfer)
}

/// `FireWeaponCollide::xfer` version 1 (`FireWeaponCollide.cpp:131`): the
/// collide module, `m_collideWeapon` behind its presence flag, and
/// `m_everFired` (never set, so false).
///
/// Retail's constructor allocates the weapon whenever the data names a
/// template. The port makes it at the first persistent shot
/// ([`ModuleState::FireWeapon`]); until then it writes the weapon as a
/// fresh one loaded at frame 0 (the creation frame is not kept). A load
/// makes the port's weapon from what it reads; the extras say whether the
/// port had made it.
fn fire_weapon_collide(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    collide_module(xfer)?;
    let ModuleXferArgs {
        list,
        ctx,
        object,
        module,
    } = args;
    let template = match crate::upgrade::module_data(list, ctx, *object, *module) {
        Some(ModuleData::FireWeaponCollide(d)) => d.collide_weapon.and_then(|k| ctx.weapons.get(k)),
        _ => return Err(invalid("a FireWeaponCollide without its data")),
    };
    let state = &mut list.objects[*object].modules[*module].state;
    let mut weapon = match (&*state, template) {
        (
            ModuleState::FireWeapon {
                weapon: Some(weapon),
                ..
            },
            _,
        ) => Some(weapon.clone()),
        (_, Some(template)) => Some(Weapon::loaded(template, 0)),
        (_, None) => None,
    };
    let mut present = weapon.is_some();
    xfer.xfer_bool(&mut present)?;
    if present {
        let w = match weapon.as_mut() {
            Some(w) => w,
            None => {
                return Err(invalid(
                    "FireWeaponCollide::xfer - m_collideWeapon present mismatch",
                ))
            }
        };
        crate::object_xfer::xfer_weapon(xfer, w, 0, ctx)?;
    }
    let mut ever_fired = false;
    xfer.xfer_bool(&mut ever_fired)?;
    if xfer.mode() == XferMode::Load && present {
        match state {
            ModuleState::FireWeapon { weapon: w, .. } => *w = weapon,
            _ => {
                *state = ModuleState::FireWeapon {
                    weapon,
                    initial_delay_frame: 0,
                }
            }
        }
    }
    Ok(())
}

/// Whether the port has made its weapon.
fn fire_weapon_collide_extras(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    let state = args.state();
    let mut made = matches!(state, ModuleState::FireWeapon { .. });
    xfer.xfer_bool(&mut made)?;
    if xfer.mode() == XferMode::Load && !made {
        *state = ModuleState::Unported;
    }
    Ok(())
}
