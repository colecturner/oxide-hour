// Based on EA's FireOCLAfterWeaponCooldownUpdate.cpp and .h; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `FireOCLAfterWeaponCooldownUpdate`: counts the shots a weapon in one
//! slot fires and, once it has stopped firing for a frame, creates an
//! object creation list whose lifetime follows how long it fired.
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{activation_masks, controlling_player};
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_data::module::{FireOclAfterWeaponCooldownUpdateModuleData, UpgradeMuxData};
use oxide_hour_data::upgrade::UpgradeCenter;
use std::io;

/// `SECONDS_PER_LOGICFRAME_REAL`.
const SECONDS_PER_LOGICFRAME_REAL: f32 = 1.0 / 30.0;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: f32 = 30.0;

/// The module's `m_valid`, `m_consecutiveShots` and `m_startFrame`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FireOclAfterWeaponCooldown {
    pub valid: bool,
    pub consecutive_shots: u32,
    pub start_frame: u32,
}

/// `resetStats`.
fn reset_stats(state: &mut FireOclAfterWeaponCooldown) {
    state.consecutive_shots = 0;
    state.start_frame = 0;
}

fn state_mut(
    list: &mut ObjectList,
    object: usize,
    module: usize,
) -> &mut FireOclAfterWeaponCooldown {
    match &mut list.objects[object].modules[module].state {
        ModuleState::FireOclAfterWeaponCooldown(state) => state,
        _ => unreachable!("a FireOCLAfterWeaponCooldownUpdate module"),
    }
}

/// `UpgradeMux::testUpgradeConditions`: with no conflict, an empty
/// activation requirement always passes; otherwise the key must meet the
/// activation requirement, all of it or any of it.
fn test_upgrade_conditions(
    mux: &UpgradeMuxData,
    key: u128,
    upgrades: &UpgradeCenter,
    name_keys: &mut NameKeyGenerator,
) -> io::Result<bool> {
    let (activation, conflicting) = activation_masks(mux, upgrades, name_keys)?;
    if key & conflicting != 0 {
        return Ok(false);
    }
    if activation == 0 {
        return Ok(true);
    }
    Ok(if mux.requires_all_triggers {
        key & activation == activation
    } else {
        key & activation != 0
    })
}

/// The lifetime `fireOCL` gives the objects it makes: the time since the
/// first counted shot, in seconds, scaled by `OCLLifetimePerSecond`
/// (milliseconds per second), then capped.
fn ocl_lifetime_frames(
    now: u32,
    start_frame: u32,
    lifetime_per_second: u32,
    max_frames: u32,
) -> u32 {
    let mut seconds = now.wrapping_sub(start_frame) as f32 * SECONDS_PER_LOGICFRAME_REAL;
    seconds *= lifetime_per_second as f32 * 0.001;
    let ocl_frames = (seconds * LOGICFRAMES_PER_SECOND) as u32;
    ocl_frames.min(max_frames)
}

/// `FireOCLAfterWeaponCooldownUpdate::fireOCL`.
fn fire_ocl(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    ocl: Option<NameKey>,
    lifetime_per_second: u32,
    max_frames: u32,
) -> io::Result<()> {
    let start_frame = state_mut(list, object, module).start_frame;
    let ocl_frames = ocl_lifetime_frames(ctx.frame, start_frame, lifetime_per_second, max_frames);

    crate::ocl::create(list, ctx, ocl, object, Some(object), ocl_frames)?;
    reset_stats(state_mut(list, object, module));
    Ok(())
}

/// `FireOCLAfterWeaponCooldownUpdate::update`, every frame. The current
/// weapon must be the module's slot and the upgrade conditions must pass
/// for a shot to count: one whose `lastFireFrame` is the frame just gone.
/// A frame with no such shot, once the weapon could have fired again,
/// fires the OCL after enough consecutive shots. Becoming invalid instead
/// fires it if the slot still holds a weapon and enough shots were
/// counted; a change of validity resets the count.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FireOclAfterWeaponCooldownUpdateModuleData,
) -> io::Result<u32> {
    // `Object`'s constructor loaded the weapon set; the port loads it on
    // first use. This is a no-op once it is loaded with the same set.
    crate::ai::attack::update_weapon_set(list, ctx, object);
    let now = ctx.frame;
    let weapon_slot = data.weapon_slot;

    let mut valid_this_frame = {
        let set = &list.objects[object].weapon_set;
        set.weapons[set.current].as_ref().is_some() && set.current == weapon_slot
    };
    let mut valid_to_fire_ocl = true;

    if valid_this_frame {
        let player = controlling_player(list, ctx, object);
        let key = ctx.players.players[player].upgrades_completed
            | list.objects[object].upgrades_completed;
        if !test_upgrade_conditions(&data.upgrade_mux, key, ctx.upgrades, ctx.name_keys)? {
            valid_this_frame = false;
            valid_to_fire_ocl = false;
        }
    }

    // `getLastShotFrame` and `getPossibleNextShotFrame` of the current
    // weapon, read before the state is changed.
    let (last_fire_frame, when_we_can_fire_again) = {
        let set = &list.objects[object].weapon_set;
        set.weapons[set.current].as_ref().map_or((0, 0), |weapon| {
            (weapon.last_fire_frame, weapon.when_we_can_fire_again)
        })
    };
    let slot_has_weapon = list.objects[object].weapon_set.weapons[weapon_slot].is_some();

    let fire = {
        let state = state_mut(list, object, module);
        if valid_this_frame {
            if last_fire_frame == now.wrapping_sub(1) {
                state.consecutive_shots = state.consecutive_shots.wrapping_add(1);
                if state.consecutive_shots == 1 {
                    // The first shot: record the frame so the time spent
                    // firing is easy to work out.
                    state.start_frame = now;
                }
                false
            } else if when_we_can_fire_again < now
                && data.min_shots_required <= state.consecutive_shots
            {
                // It could have fired but did not.
                true
            } else {
                false
            }
        } else if valid_to_fire_ocl
            && slot_has_weapon
            && data.min_shots_required <= state.consecutive_shots
        {
            // The slot stopped being current: the weapon was switched away.
            true
        } else {
            false
        }
    };

    if fire {
        fire_ocl(
            list,
            ctx,
            object,
            module,
            data.ocl,
            data.ocl_lifetime_per_second,
            data.ocl_max_frames,
        )?;
    }

    let state = state_mut(list, object, module);
    if valid_this_frame != state.valid {
        // The validity changed, so reset all the values.
        state.valid = valid_this_frame;
        reset_stats(state);
    }
    Ok(UPDATE_SLEEP_NONE)
}

#[cfg(test)]
mod tests {
    use super::ocl_lifetime_frames;

    #[test]
    fn the_lifetime_is_the_time_spent_firing_scaled_and_capped() {
        // Four logic frames of firing, 10000 ms of lifetime per second.
        assert_eq!(ocl_lifetime_frames(4, 0, 10000, 180000), 40);
        // The stock 180000 ms cap is 5400 frames and does not bind here.
        assert_eq!(ocl_lifetime_frames(8, 0, 10000, 5400), 80);
        // A 1000 ms cap is 30 frames.
        assert_eq!(ocl_lifetime_frames(8, 0, 10000, 30), 30);
    }
}
