// Based on EA's ObjectHelper.cpp, ObjectSMCHelper.cpp, StatusDamageHelper.cpp,
// SubdualDamageHelper.cpp, ObjectRepulsorHelper.cpp, ObjectDefectionHelper.cpp,
// ObjectWeaponStatusHelper.cpp, TempWeaponBonusHelper.cpp and FiringTracker.cpp
// (each class's xfer); see reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The helper modules every object gets, and `FiringTracker`.
use super::{object_helper, update_module, ModuleXfer, ModuleXferArgs};
use crate::module::ModuleState;
use crate::object_xfer::{invalid, version, xfer_enum};
use iron_dunes_core::xfer::{Xfer, XferMode};
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"ObjectSMCHelper" | b"ObjectRepulsorHelper" | b"ObjectWeaponStatusHelper" => {
            ModuleXfer::retail(plain_helper)
        }
        b"StatusDamageHelper" => ModuleXfer::retail(status_damage),
        b"SubdualDamageHelper" => ModuleXfer::with_extras(subdual_damage, subdual_damage_extras),
        b"ObjectDefectionHelper" => ModuleXfer::retail(defection),
        b"TempWeaponBonusHelper" => ModuleXfer::retail(temp_weapon_bonus),
        b"FiringTracker" => ModuleXfer::with_extras(firing_tracker, firing_tracker_extras),
        _ => return None,
    })
}

/// A helper whose own `xfer` adds only its version.
fn plain_helper(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    object_helper(xfer, args)
}

/// `StatusDamageHelper::xfer` version 1: `m_statusToHeal` (an enum) and
/// `m_frameToHeal`.
fn status_damage(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    object_helper(xfer, args)?;
    let ModuleState::StatusDamage(helper) = args.state() else {
        return Err(invalid("a StatusDamageHelper without its state"));
    };
    xfer_enum(xfer, &mut helper.status_to_heal)?;
    xfer.xfer_unsigned_int(&mut helper.frame_to_heal)
}

/// `SubdualDamageHelper::xfer` version 1: `m_healingStepCountdown`. The
/// port makes the helper's state the first time subdual damage reaches
/// it; until then the countdown is the constructor's 0.
fn subdual_damage(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    object_helper(xfer, args)?;
    let state = args.state();
    let mut countdown = match state {
        ModuleState::SubdualDamageHelper {
            healing_step_countdown,
        } => *healing_step_countdown as u32,
        _ => 0,
    };
    xfer.xfer_unsigned_int(&mut countdown)?;
    if xfer.mode() == XferMode::Load {
        if let ModuleState::SubdualDamageHelper {
            healing_step_countdown,
        } = state
        {
            *healing_step_countdown = countdown as i32;
        } else if countdown != 0 {
            *state = ModuleState::SubdualDamageHelper {
                healing_step_countdown: countdown as i32,
            };
        }
    }
    Ok(())
}

/// Whether the port has made the subdual helper's state.
fn subdual_damage_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let state = args.state();
    let mut made = matches!(state, ModuleState::SubdualDamageHelper { .. });
    xfer.xfer_bool(&mut made)?;
    if xfer.mode() == XferMode::Load {
        match (made, &*state) {
            (true, ModuleState::SubdualDamageHelper { .. }) | (false, ModuleState::Helper) => {}
            (true, _) => {
                *state = ModuleState::SubdualDamageHelper {
                    healing_step_countdown: 0,
                }
            }
            (false, _) => *state = ModuleState::Helper,
        }
    }
    Ok(())
}

/// `ObjectDefectionHelper::xfer` version 1: the detection timer's start
/// and end, then the client's flash phase and FX flag. The port keeps the
/// end on the object; the start, which only the flashing reads, is written
/// as 0.
fn defection(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    object_helper(xfer, args)?;
    let mut start = 0;
    xfer.xfer_unsigned_int(&mut start)?;
    xfer.xfer_unsigned_int(&mut args.object().defection_detection_end)?;
    let mut flash_phase = 0.0;
    xfer.xfer_real(&mut flash_phase)?;
    let mut do_fx = false;
    xfer.xfer_bool(&mut do_fx)
}

/// `TempWeaponBonusHelper::xfer` version 1: `m_currentBonus` (an enum)
/// and `m_frameToRemove`.
fn temp_weapon_bonus(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    object_helper(xfer, args)?;
    let ModuleState::TempWeaponBonus {
        current_bonus,
        frame_to_remove,
    } = args.state()
    else {
        return Err(invalid("a TempWeaponBonusHelper without its state"));
    };
    xfer.xfer_int(current_bonus)?;
    xfer.xfer_unsigned_int(frame_to_remove)
}

/// `FiringTracker::xfer` version 1: the update module, then
/// `m_consecutiveShots`, `m_victimID` and `m_frameToStartCooldown`. The
/// port keeps the tracker on the weapon set.
fn firing_tracker(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let tracker = &mut args.object().weapon_set.firing_tracker;
    xfer.xfer_int(&mut tracker.consecutive_shots)?;
    xfer.xfer_object_id(&mut tracker.victim)?;
    xfer.xfer_unsigned_int(&mut tracker.frame_to_start_cooldown)
}

/// The tracker's `m_frameToForceReload` and `m_frameToStopLoopingSound`,
/// which retail's layout leaves out.
fn firing_tracker_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let tracker = &mut args.object().weapon_set.firing_tracker;
    xfer.xfer_unsigned_int(&mut tracker.frame_to_force_reload)?;
    xfer.xfer_unsigned_int(&mut tracker.frame_to_stop_looping_sound)
}
