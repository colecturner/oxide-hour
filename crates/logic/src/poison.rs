// Based on EA's PoisonedBehavior.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PoisonedBehavior`: poison damage infects an object, which takes the
//! dose again every so often until the poison runs out. The tint is the
//! drawable's.
use crate::body::{attempt_damage, wake_module, DamageInfo};
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use oxide_hour_data::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_data::module::PoisonedBehaviorModuleData;
use std::io;

/// `PoisonedBehavior`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PoisonedState {
    pub damage_frame: u32,
    pub overall_stop_frame: u32,
    pub damage_amount: f32,
    /// An index into [`DEATH_NAMES`](oxide_hour_data::armor::DEATH_NAMES).
    pub death_type: usize,
}

fn state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut PoisonedState {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Poisoned(state) => state,
        _ => unreachable!("a PoisonedBehavior"),
    }
}

/// `calcSleepTime`: forever once over or stopping this frame, then until
/// its next frame (`frameToSleepTime`, which continues on a frame gone by).
fn calc_sleep_time(state: &PoisonedState, now: u32) -> u32 {
    if state.overall_stop_frame == 0 || state.overall_stop_frame == now {
        return UPDATE_SLEEP_FOREVER;
    }
    let frame = state.damage_frame.min(state.overall_stop_frame);
    if frame > now {
        frame - now
    } else {
        UPDATE_SLEEP_NONE
    }
}

/// `onDamage`: only poison damage starts the effects (`startPoisonedEffects`).
/// The actual damage dealt is the dose, the poison lasts from now, and a
/// damage timer already running keeps counting, unless the new one is sooner.
pub(crate) fn on_damage(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PoisonedBehaviorModuleData,
    info: &DamageInfo,
    dealt: f32,
) {
    if DAMAGE_TYPE_NAMES[info.damage_type] != "POISON" {
        return;
    }
    let now = ctx.frame;
    let state = state_mut(list, object, module);
    state.damage_amount = dealt;
    state.overall_stop_frame = now + data.poison_duration;
    let next = now + data.poison_damage_interval;
    state.damage_frame = if state.damage_frame != 0 {
        state.damage_frame.min(next)
    } else {
        next
    };
    state.death_type = info.death_type;
    let sleep = calc_sleep_time(state, now);
    wake_module(list, ctx, object, module, sleep);
}

/// `onHealing`: any healing cures it (`stopPoisonedEffects`).
pub(crate) fn on_healing(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let state = state_mut(list, object, module);
    *state = PoisonedState {
        death_type: state.death_type,
        ..PoisonedState::default()
    };
    wake_module(list, ctx, object, module, UPDATE_SLEEP_FOREVER);
}

/// `update`: the dose as unresistable damage, as poison would infect it
/// again, from no one, and the end of the effects unless it killed.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PoisonedBehaviorModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    let state = *state_mut(list, object, module);
    if state.overall_stop_frame == 0 {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if state.damage_frame != 0 && now >= state.damage_frame {
        let info = DamageInfo {
            damage_type: DAMAGE_TYPE_NAMES
                .iter()
                .position(|&n| n == "UNRESISTABLE")
                .expect("the unresistable damage type"),
            death_type: state.death_type,
            source: None,
            amount: state.damage_amount,
            kill: false,
            status_type: 0,
        };
        let mark = list.fx_events.len();
        attempt_damage(list, ctx, object, &info)?;
        // `m_damageFXOverride = DAMAGE_POISON`: the visual is poison's.
        let id = list.objects[object].id;
        let poison = DAMAGE_TYPE_NAMES
            .iter()
            .position(|&n| n == "POISON")
            .expect("the poison damage type");
        list.fx_events.override_damage_fx_type(mark, id, poison);
        state_mut(list, object, module).damage_frame = now + data.poison_damage_interval;
    }
    let dead = list.objects[object].effectively_dead;
    let state = state_mut(list, object, module);
    if state.overall_stop_frame != 0 && now >= state.overall_stop_frame && !dead {
        *state = PoisonedState {
            death_type: state.death_type,
            ..PoisonedState::default()
        };
    }
    Ok(calc_sleep_time(state, now))
}
