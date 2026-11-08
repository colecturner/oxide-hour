// Based on EA's SpyVisionUpdate.cpp and .h and the spy-vision parts of
// Object.cpp, Player.cpp, SabotageInternetCenterCrateCollide.cpp and
// SpyVisionSpecialPower.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SpyVisionUpdate`: a special power or upgrade makes every enemy object
//! that passes `SpyOnKindof` clear the shroud for the spy's player, for a
//! while or permanently, and a sabotage disables it.
//!
//! The spied marks are the targets' own `Object::vision_spied_by`/
//! `vision_spied_mask` state, exactly as `Object::setVisionSpied` keeps
//! them, so `Object::look` re-adds the spy's mask whenever a target moves.
//! The display's and radar's shroud updates that a looker edge triggers
//! (`TheDisplay`/`TheRadar`) are client state.
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::partition::relationship_to_default_team;
use crate::player::{Player, Relationship};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::controlling_player;
use iron_dunes_data::module::SpyVisionUpdateModuleData;

/// `SpyVisionUpdate`'s own state: `m_deactivateFrame`,
/// `m_disabledUntilFrame`, `m_currentlyActive` and
/// `m_resetTimersNextUpdate`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpyVision {
    /// `m_deactivateFrame`, `UINT_MAX` while permanent.
    pub deactivate_frame: u32,
    /// `m_disabledUntilFrame` (sabotaged, EMP'd, ...).
    pub disabled_until_frame: u32,
    /// `m_currentlyActive`.
    pub currently_active: bool,
    /// `m_resetTimersNextUpdate`.
    pub reset_timers_next_update: bool,
}

impl Default for SpyVision {
    /// `SpyVisionUpdate::SpyVisionUpdate`: inactive, no timer, asleep.
    fn default() -> Self {
        Self {
            deactivate_frame: 0,
            disabled_until_frame: 0,
            currently_active: false,
            reset_timers_next_update: false,
        }
    }
}

/// `SpyVisionUpdate::activateSpyVision`: set the deactivation frame, do
/// the activation work for the controlling player, then wake at it (or
/// never when the duration is `0`, a permanent activation).
pub fn activate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpyVisionUpdateModuleData,
    duration: u32,
) {
    let now = ctx.frame;
    let state = state_mut(list, object, module);
    state.deactivate_frame = if duration == 0 {
        u32::MAX
    } else {
        now.wrapping_add(duration)
    };
    do_activation_work(
        list,
        ctx,
        object,
        module,
        data,
        controlling_player(list, ctx, object),
        true,
    );
    let delay = if duration == 0 {
        UPDATE_SLEEP_FOREVER
    } else {
        duration
    };
    crate::body::wake_module(list, ctx, object, module, delay);
}

/// `SpyVisionUpdate::setDisabledUntilFrame`: a future frame turns the
/// vision off now, remembers the disable and sleeps until it expires; a
/// past frame is the wakeup, which turns it on again from `update`.
pub fn set_disabled_until_frame(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpyVisionUpdateModuleData,
    frame: u32,
) {
    let now = ctx.frame;
    if frame > now {
        if state_mut(list, object, module).currently_active {
            do_activation_work(
                list,
                ctx,
                object,
                module,
                data,
                controlling_player(list, ctx, object),
                false,
            );
        }
        let state = state_mut(list, object, module);
        state.disabled_until_frame = frame;
        state.reset_timers_next_update = true;
        crate::body::wake_module(list, ctx, object, module, frame - now);
    } else {
        let state = state_mut(list, object, module);
        state.disabled_until_frame = now;
        state.reset_timers_next_update = true;
        crate::body::wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
    }
}

/// `SpyVisionUpdate::onCapture`: while on, flick the switch so the old
/// owner's marks come off and the new owner's go on. The wake timer is
/// left where it was.
pub fn on_capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpyVisionUpdateModuleData,
    old_owner: usize,
    new_owner: usize,
) {
    if !state_mut(list, object, module).currently_active {
        return;
    }
    do_activation_work(list, ctx, object, module, data, old_owner, false);
    do_activation_work(list, ctx, object, module, data, new_owner, true);
}

/// `SpyVisionUpdate::onDisabledEdge`: disabled sets an essentially
/// permanent disable; enabled is the wakeup.
pub fn on_disabled_edge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpyVisionUpdateModuleData,
    now_disabled: bool,
) {
    set_disabled_until_frame(
        list,
        ctx,
        object,
        module,
        data,
        if now_disabled { u32::MAX } else { 0 },
    );
}

/// `SpyVisionUpdate::onDelete`: if it was left on, turn it off.
pub fn on_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpyVisionUpdateModuleData,
) {
    if state_mut(list, object, module).currently_active {
        do_activation_work(
            list,
            ctx,
            object,
            module,
            data,
            controlling_player(list, ctx, object),
            false,
        );
    }
}

/// `SpyVisionUpdate::upgradeImplementation`: a self-powered module that
/// needs its upgrade activates for `SelfPoweredDuration` (never, when
/// zero) the first time the upgrade fires. `UpgradeMux::giveSelfUpgrade`
/// calls this before it marks the upgrade executed, so the
/// `!isAlreadyUpgraded()` test is true then.
pub fn upgrade_implementation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpyVisionUpdateModuleData,
) {
    if data.needs_upgrade {
        activate(list, ctx, object, module, data, data.self_powered_duration);
    }
}

/// `SpyVisionUpdate::update`: the reset-after-disable timers, then the
/// deactivation or a self-powered reactivation, then the next sleep.
pub fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpyVisionUpdateModuleData,
) -> u32 {
    let now = ctx.frame;
    let state = state_mut(list, object, module);
    // Once a disable has completed and the module wakes from it, the
    // interval starts over so it has to wait before going on again; with
    // no interval it turns on at once, but only for self-powered objects.
    if state.reset_timers_next_update {
        state.reset_timers_next_update = false;
        if data.self_powered {
            if data.self_powered_interval == 0 {
                // An always on self-powered special: back on now.
                do_activation_work(
                    list,
                    ctx,
                    object,
                    module,
                    data,
                    controlling_player(list, ctx, object),
                    true,
                );
                return UPDATE_SLEEP_FOREVER;
            }
            // Wait the interval before going on again.
            return data.self_powered_interval;
        }
    }

    let state = state_mut(list, object, module);
    if state.currently_active && state.deactivate_frame <= now {
        do_activation_work(
            list,
            ctx,
            object,
            module,
            data,
            controlling_player(list, ctx, object),
            false,
        );
        state_mut(list, object, module).deactivate_frame = 0;
    } else if !state.currently_active && data.self_powered {
        do_activation_work(
            list,
            ctx,
            object,
            module,
            data,
            controlling_player(list, ctx, object),
            true,
        );
        let state = state_mut(list, object, module);
        state.deactivate_frame = if data.self_powered_duration == 0 {
            u32::MAX
        } else {
            now.wrapping_add(data.self_powered_duration)
        };
    }

    if data.self_powered {
        if state_mut(list, object, module).currently_active {
            data.self_powered_duration
        } else {
            data.self_powered_interval
        }
    } else {
        UPDATE_SLEEP_FOREVER
    }
}

/// `SpyVisionUpdate::doActivationWork`: for every player that is an enemy
/// of `player_to_set_for`, mark that player's objects of `SpyOnKindof` as
/// spied by that player (or clear the mark). `m_currentlyActive` follows
/// `setting`.
fn do_activation_work(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpyVisionUpdateModuleData,
    player_to_set_for: usize,
    setting: bool,
) {
    for player in 0..ctx.players.player_count {
        if relationship_to_default_team(ctx, player_to_set_for, player) != Relationship::Enemies {
            continue;
        }
        Player::set_units_vision_spied(
            list,
            ctx,
            player,
            setting,
            data.spy_on_kind_of,
            player_to_set_for,
        );
    }
    state_mut(list, object, module).currently_active = setting;
}

fn state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut SpyVision {
    match &mut list.objects[object].modules[module].state {
        ModuleState::SpyVision(state) => state,
        _ => unreachable!("a SpyVisionUpdate"),
    }
}
