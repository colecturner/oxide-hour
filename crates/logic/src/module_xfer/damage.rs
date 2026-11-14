// Based on EA's BoneFXDamage.cpp and TransitionDamageFX.cpp (each class's
// xfer), in Source/GameLogic/Object/Damage/; see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `Damage` directory's module classes' `xfer`s.
use super::{damage_module, ModuleXfer, ModuleXferArgs};
use crate::object_xfer::version;
use iron_dunes_core::xfer::Xfer;
use std::io;

/// `BODYDAMAGETYPE_COUNT` times `DAMAGE_MODULE_MAX_FX`.
const PARTICLE_SYSTEM_IDS: usize = 4 * 12;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"BoneFXDamage" => ModuleXfer::retail(bone_fx_damage),
        b"TransitionDamageFX" => ModuleXfer::retail(transition_damage_fx),
        _ => return None,
    })
}

/// `BoneFXDamage::xfer` version 1 (`BoneFXDamage.cpp:96`): the damage module
/// alone.
fn bone_fx_damage(xfer: &mut dyn Xfer, _args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    damage_module(xfer)
}

/// `TransitionDamageFX::xfer` version 1 (`TransitionDamageFX.cpp:444`): the
/// damage module, then `m_particleSystemID` (one `xferUser` of every damage
/// state's systems). The particle systems are the client's, which the port
/// does not make: it writes the constructor's `INVALID_PARTICLE_SYSTEM_ID`
/// for each, and a load ignores them.
fn transition_damage_fx(xfer: &mut dyn Xfer, _args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    damage_module(xfer)?;
    let mut ids = [0u8; PARTICLE_SYSTEM_IDS * 4];
    xfer.xfer_user(&mut ids)
}
