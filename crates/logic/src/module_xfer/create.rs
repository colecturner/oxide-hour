// Based on EA's GrantUpgradeCreate.cpp, LockWeaponCreate.cpp,
// PreorderCreate.cpp, SpecialPowerCreate.cpp, SupplyCenterCreate.cpp,
// SupplyWarehouseCreate.cpp and VeterancyGainCreate.cpp (each class's xfer),
// in Source/GameLogic/Object/Create/; see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `Create` directory's module classes' `xfer`s.
use super::{create_module, ModuleXfer, ModuleXferArgs};
use crate::module::ModuleState;
use crate::object_xfer::{invalid, version};
use iron_dunes_core::xfer::Xfer;
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"GrantUpgradeCreate"
        | b"LockWeaponCreate"
        | b"PreorderCreate"
        | b"SpecialPowerCreate"
        | b"SupplyCenterCreate"
        | b"SupplyWarehouseCreate"
        | b"VeterancyGainCreate" => ModuleXfer::retail(plain_create),
        _ => return None,
    })
}

/// A class whose own `xfer` adds only its version to `CreateModule::xfer`
/// (version 1 each): `GrantUpgradeCreate` (`GrantUpgradeCreate.cpp:160`),
/// `LockWeaponCreate` (`LockWeaponCreate.cpp:112`), `PreorderCreate`
/// (`PreorderCreate.cpp:92`), `SpecialPowerCreate`
/// (`SpecialPowerCreate.cpp:91`), `SupplyCenterCreate`
/// (`SupplyCenterCreate.cpp:97`), `SupplyWarehouseCreate`
/// (`SupplyWarehouseCreate.cpp:88`) and `VeterancyGainCreate`
/// (`VeterancyGainCreate.cpp:117`). Each one's `m_needToRunOnBuildComplete`
/// is its [`ModuleState::Create`].
fn plain_create(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let ModuleState::Create {
        need_to_run_on_build_complete,
    } = args.state()
    else {
        return Err(invalid("a create module without its state"));
    };
    create_module(xfer, need_to_run_on_build_complete)
}
