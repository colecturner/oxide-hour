// Based on EA's StatusDamageHelper.cpp and Object.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `StatusDamageHelper` and `Object::doStatusDamage`: the one object status
//! bit a `DAMAGE_STATUS` weapon sets, cleared on a timer.
//!
//! `ActiveBody::attemptDamage` turns the weapon's damage amount (msec) into
//! whole frames with `ConvertDurationFromMsecsToFrames` and
//! `REAL_TO_INT_CEIL`, then calls `Object::doStatusDamage`. The helper
//! floors that Real again, clears any different status it was healing, sets
//! the new one, and wakes at `now + duration` (`reference/ea-ActiveBody.cpp`
//! 484-491, `reference/ea-Object.cpp` 5281-5286,
//! `reference/ea-StatusDamageHelper.cpp` 41-96).
use crate::object::{NewObjectContext, ObjectList};
use crate::properties::{clear_object_status, set_object_status};
use crate::update::UPDATE_SLEEP_FOREVER;
use std::io;

/// `OBJECT_STATUS_NONE`, index zero of
/// [`OBJECT_STATUS_NAMES`](iron_dunes_data::weapon::OBJECT_STATUS_NAMES).
pub const OBJECT_STATUS_NONE: usize = 0;

/// `StatusDamageHelper::m_statusToHeal` and `m_frameToHeal`: the status
/// type this helper set (`OBJECT_STATUS_NONE` for none) and the frame its
/// update clears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusDamageHelper {
    /// An index into
    /// [`OBJECT_STATUS_NAMES`](iron_dunes_data::weapon::OBJECT_STATUS_NAMES).
    pub status_to_heal: usize,
    pub frame_to_heal: u32,
}

impl Default for StatusDamageHelper {
    fn default() -> Self {
        Self::new()
    }
}

impl StatusDamageHelper {
    /// `StatusDamageHelper::StatusDamageHelper`: no status, asleep forever.
    pub const fn new() -> Self {
        Self {
            status_to_heal: OBJECT_STATUS_NONE,
            frame_to_heal: 0,
        }
    }

    /// `StatusDamageHelper::doStatusDamage`: clear any different status,
    /// set this one, and remember `now + floor(duration)` frames. Returns
    /// the delay its `setWakeFrame` is given; the caller owns the module
    /// schedule.
    pub fn do_status_damage(
        &mut self,
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        object: usize,
        status: usize,
        duration: f32,
    ) -> io::Result<u32> {
        let duration_as_int = crate::partition::real_to_int_floor(duration);

        // Clear any different status we may have. Re-getting the same
        // status will just reset the timer.
        if self.status_to_heal != status {
            self.clear_status_condition(list, ctx, object)?;
        }

        set_object_status(list, ctx, object, status_mask(status), true)?;
        self.status_to_heal = status;
        self.frame_to_heal = ctx.frame.wrapping_add(duration_as_int as u32);
        Ok(duration_as_int as u32)
    }

    /// `StatusDamageHelper::clearStatusCondition`: clear the one status
    /// this helper set, leaving every other status alone.
    pub fn clear_status_condition(
        &mut self,
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        object: usize,
    ) -> io::Result<()> {
        if self.status_to_heal != OBJECT_STATUS_NONE {
            clear_object_status(list, ctx, object, status_mask(self.status_to_heal))?;
            self.status_to_heal = OBJECT_STATUS_NONE;
            self.frame_to_heal = 0;
        }
        Ok(())
    }

    /// `StatusDamageHelper::update`: sleep driven, so an update means the
    /// timer is ready; clear the status and sleep forever.
    pub fn update(
        &mut self,
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        object: usize,
    ) -> io::Result<u32> {
        // The original's debug assertion; the scheduler never wakes the
        // helper before `m_frameToHeal`.
        debug_assert!(
            self.frame_to_heal <= ctx.frame,
            "StatusDamageHelper woke up too soon."
        );
        self.clear_status_condition(list, ctx, object)?;
        Ok(UPDATE_SLEEP_FOREVER)
    }
}

/// `MAKE_OBJECT_STATUS_MASK(status)`: one status type's bit. Like
/// `std::bitset::set`, `OBJECT_STATUS_NONE` is bit zero of the mask.
pub const fn status_mask(status: usize) -> u128 {
    1u128 << status
}

/// `ConvertDurationFromMsecsToFrames` followed by `REAL_TO_INT_CEIL`, as
/// `ActiveBody::attemptDamage`'s `DAMAGE_STATUS` case converts a weapon's
/// damage amount (msec) before passing it to the helper as a Real.
pub fn status_duration_from_msecs(msecs: f32) -> f32 {
    let frames = iron_dunes_data::fields::duration_msecs_to_frames(msecs);
    crate::partition::real_to_int_ceil(frames) as f32
}
