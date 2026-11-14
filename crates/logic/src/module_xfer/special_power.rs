// Based on EA's SpecialPowerModule.cpp, OCLSpecialPower.cpp,
// BaikonurLaunchPower.cpp, CashBountyPower.cpp, CashHackSpecialPower.cpp,
// CleanupAreaPower.cpp, DefectorSpecialPower.cpp, DemoralizeSpecialPower.cpp,
// FireWeaponPower.cpp, SpecialAbility.cpp and SpyVisionSpecialPower.cpp (each
// class's xfer); see reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The special power modules, `SpecialPowerModule` and its classes.
use super::{behavior_module, ModuleXfer, ModuleXferArgs};
use crate::module::ModuleState;
use crate::object_xfer::{invalid, version};
use crate::special_power::SpecialPowerTimer;
use iron_dunes_core::xfer::Xfer;
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        // Each class's own `xfer` adds only its version 1 to the base's:
        // BaikonurLaunchPower.cpp:140, CashBountyPower.cpp:198,
        // CashHackSpecialPower.cpp:197, CleanupAreaPower.cpp:123,
        // DefectorSpecialPower.cpp:153, DemoralizeSpecialPower.cpp:208
        // (not registered in Zero Hour), FireWeaponPower.cpp:199,
        // OCLSpecialPower.cpp:271, SpecialAbility.cpp:120 and
        // SpyVisionSpecialPower.cpp:145.
        b"BaikonurLaunchPower"
        | b"CashBountyPower"
        | b"CashHackSpecialPower"
        | b"CleanupAreaPower"
        | b"DefectorSpecialPower"
        | b"DemoralizeSpecialPower"
        | b"FireWeaponPower"
        | b"OCLSpecialPower"
        | b"SpecialAbility"
        | b"SpyVisionSpecialPower" => ModuleXfer::retail(plain_power),
        _ => return None,
    })
}

/// A special power class whose own `xfer` adds only its version.
fn plain_power(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let ModuleState::SpecialPower(timer) = args.state() else {
        return Err(invalid("a special power module without its timer"));
    };
    special_power_module(xfer, timer)
}

/// `SpecialPowerModule::xfer` version 1 (SpecialPowerModule.cpp:820): the
/// behavior module, then `m_availableOnFrame`, `m_pausedCount` (an `Int`),
/// `m_pausedOnFrame` and `m_pausedPercent`. The timer's power is its
/// module data's template, which the constructor set.
fn special_power_module(xfer: &mut dyn Xfer, timer: &mut SpecialPowerTimer) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)?;
    xfer.xfer_unsigned_int(&mut timer.available_on_frame)?;
    let mut paused_count = timer.paused_count as i32;
    xfer.xfer_int(&mut paused_count)?;
    timer.paused_count = paused_count as u32;
    xfer.xfer_unsigned_int(&mut timer.paused_on_frame)?;
    xfer.xfer_real(&mut timer.paused_percent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dunes_core::xfer::{XferLoad, XferSave};
    use std::io::Cursor;

    #[test]
    fn a_special_power_timer_round_trips_in_retail_layout() {
        let mut saved = SpecialPowerTimer {
            power: b"SuperweaponScudStorm".to_vec(),
            available_on_frame: 12345,
            paused_count: 2,
            paused_on_frame: 999,
            paused_percent: 0.375,
        };
        let mut xfer = XferSave::new(Cursor::new(Vec::new()));
        special_power_module(&mut xfer, &mut saved).unwrap();
        let bytes = xfer.into_inner().into_inner();
        // Four versions (this class, BehaviorModule, ObjectModule, Module),
        // then four four-byte fields.
        assert_eq!(bytes.len(), 4 + 4 * 4);

        let mut loaded = SpecialPowerTimer {
            power: saved.power.clone(),
            ..SpecialPowerTimer::default()
        };
        let mut xfer = XferLoad::new(Cursor::new(&bytes[..]));
        special_power_module(&mut xfer, &mut loaded).unwrap();
        assert_eq!(loaded, saved);
    }
}
