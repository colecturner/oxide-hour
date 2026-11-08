// Based on EA's ProneUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ProneUpdate`, an object that cowers for a while after damage: the
//! damage it takes turns into prone frames, and the frame loop's
//! `ProneUpdate::update` counts them down and clears the effects at zero.
//! The update lives in [`crate::frame_updates`] with the other frame
//! modules; this is the damage hook that starts the countdown.

use crate::art::condition_bit;
use crate::module::ModuleState;
use crate::object::ObjectList;

/// `OBJECT_STATUS_NO_ATTACK`.
const OBJECT_STATUS_NO_ATTACK: u128 = 1 << 6;

/// `ProneUpdate::goProne`: `m_actualDamageDealt`, converted to an `Int`
/// (truncated, as C++ converts it), times `DamageToFramesRatio` adds to
/// `m_proneFrames`; only a target that was not already prone starts the
/// effects, and only if it now has frames to cower. The arithmetic goes
/// through a `Real`, as `Int += Real` converts the sum, so the frames are
/// truncated once at the end rather than per term.
pub(crate) fn go_prone(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    damage_to_frames_ratio: f32,
    actual_damage_dealt: f32,
) {
    let ModuleState::Prone { frames } = list.objects[object].modules[module].state else {
        unreachable!("a ProneUpdate");
    };
    let was_prone = frames > 0;
    // `Int damageTaken = damageInfo->out.m_actualDamageDealt`.
    let damage_taken = actual_damage_dealt as i32;
    let frames = (frames as f32 + damage_taken as f32 * damage_to_frames_ratio) as i32;
    list.objects[object].modules[module].state = ModuleState::Prone { frames };
    if !was_prone && frames > 0 {
        start_prone_effects(list, object);
    }
}

/// `ProneUpdate::startProneEffects`: the drawable's prone model condition,
/// then `OBJECT_STATUS_NO_ATTACK`. `stopProneEffects` is the update's
/// clearing of both at zero (see [`crate::frame_updates`]).
fn start_prone_effects(list: &mut ObjectList, object: usize) {
    list.objects[object].module_conditions |= condition_bit("PRONE");
    list.objects[object].status |= OBJECT_STATUS_NO_ATTACK;
}
