// Based on EA's FlammableUpdate.cpp and FireSpreadUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `FlammableUpdate`: enough flame damage sets an object alight, which
//! burns it and hurts it for a while. The sounds, model conditions and the
//! body's particles are the client's.
use crate::art::condition_bit;
use crate::body::{attempt_damage, wake_module, DamageInfo};
use crate::death::status_bit;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::update::UPDATE_SLEEP_FOREVER;
use crate::upgrade::module_data;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{FlammableUpdateModuleData, ModuleData};
use std::io;

/// `FlammabilityStatusType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlammabilityStatus {
    #[default]
    Normal,
    Aflame,
    Burned,
}

/// `FlammableUpdate`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Flammable {
    pub status: FlammabilityStatus,
    pub aflame_end_frame: u32,
    pub burned_end_frame: u32,
    pub damage_end_frame: u32,
    pub flame_damage_limit: f32,
    pub last_flame_damage_dealt: u32,
}

fn state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut Flammable {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Flammable(state) => state,
        _ => unreachable!("a FlammableUpdate"),
    }
}

/// `calcSleepTime`: while aflame, until the soonest of its timers to come.
fn calc_sleep_time(state: &Flammable, now: u32) -> u32 {
    if state.status != FlammabilityStatus::Aflame
        || state.aflame_end_frame == 0
        || state.aflame_end_frame <= now
    {
        return UPDATE_SLEEP_FOREVER;
    }
    let mut soonest = state.aflame_end_frame;
    for frame in [state.burned_end_frame, state.damage_end_frame] {
        if frame != 0 && frame < soonest && frame > now {
            soonest = frame;
        }
    }
    soonest - now
}

/// `onDamage`: flame or a particle beam, long after the last, resets the
/// limit. Not aflame or burned, the damage dealt counts against it, and
/// past it the object tries to ignite.
pub(crate) fn on_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FlammableUpdateModuleData,
    damage_type: usize,
    dealt: f32,
) {
    if !matches!(DAMAGE_TYPE_NAMES[damage_type], "FLAME" | "PARTICLE_BEAM") {
        return;
    }
    let now = ctx.frame;
    let on_fire =
        list.objects[object].status & (status_bit!("AFLAME") | status_bit!("BURNED")) != 0;
    let state = state_mut(list, object, module);
    if now.wrapping_sub(data.flame_damage_expiration_delay) > state.last_flame_damage_dealt {
        state.flame_damage_limit = data.flame_damage_limit;
    }
    state.last_flame_damage_dealt = now;
    if !on_fire {
        state.flame_damage_limit -= dealt;
        if state.flame_damage_limit <= 0.0 {
            try_to_ignite(list, ctx, object, module, data);
        }
    }
}

/// `wouldIgnite`: only a normal object can catch fire.
pub(crate) fn would_ignite(list: &ObjectList, object: usize, module: usize) -> bool {
    match &list.objects[object].modules[module].state {
        ModuleState::Flammable(state) => state.status == FlammabilityStatus::Normal,
        _ => false,
    }
}

/// `tryToIgnite`: only a normal object, which is aflame from now and starts
/// its fire spreading (a random delay until its first try).
pub(crate) fn try_to_ignite(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FlammableUpdateModuleData,
) {
    if state_mut(list, object, module).status != FlammabilityStatus::Normal {
        return;
    }
    list.objects[object].status |= status_bit!("AFLAME");
    // `setModelConditionState(MODELCONDITION_AFLAME)`: a container sees the
    // change in its next update (`monitorConditionChanges`) and redeploys.
    list.objects[object].module_conditions |= condition_bit("AFLAME");
    let spreading = (0..list.objects[object].modules.len()).find_map(|m| {
        match module_data(list, ctx, object, m) {
            Some(ModuleData::FireSpreadUpdate(d)) => Some((m, d)),
            _ => None,
        }
    });
    if let Some((m, d)) = spreading {
        let delay = ctx
            .random
            .inclusive_i32(d.min_spread_try_delay as i32, d.max_spread_try_delay as i32);
        wake_module(list, ctx, object, m, (delay as u32).max(1));
    }
    let now = ctx.frame;
    let state = state_mut(list, object, module);
    state.status = FlammabilityStatus::Aflame;
    state.aflame_end_frame = now + data.aflame_duration;
    state.burned_end_frame = if data.burned_delay != 0 {
        now + data.burned_delay
    } else {
        0
    };
    state.damage_end_frame = if data.aflame_damage_delay != 0 {
        now + data.aflame_damage_delay
    } else {
        0
    };
    let sleep = calc_sleep_time(state, now);
    wake_module(list, ctx, object, module, sleep);
}

/// `update`: the flames hurt it (`doAflameDamage`, as from itself), it
/// burns, and at the end of its time it is out: free to burn again unless
/// it burned.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FlammableUpdateModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    let damage_end_frame = state_mut(list, object, module).damage_end_frame;
    if damage_end_frame != 0 && now >= damage_end_frame {
        state_mut(list, object, module).damage_end_frame = now + data.aflame_damage_delay;
        let info = DamageInfo {
            damage_type: DAMAGE_TYPE_NAMES
                .iter()
                .position(|&n| n == "FLAME")
                .expect("the flame damage type"),
            death_type: DEATH_NAMES
                .iter()
                .position(|&n| n == "BURNED")
                .expect("the burned death type"),
            source: Some(object),
            amount: data.aflame_damage_amount as f32,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, object, &info)?;
    }
    let burned_end_frame = state_mut(list, object, module).burned_end_frame;
    if burned_end_frame != 0 && now >= burned_end_frame {
        list.objects[object].status |= status_bit!("BURNED");
        list.objects[object].module_conditions |= condition_bit("SMOLDERING");
    }
    let aflame_end_frame = state_mut(list, object, module).aflame_end_frame;
    if aflame_end_frame != 0 && now >= aflame_end_frame {
        let burned = list.objects[object].status & status_bit!("BURNED") != 0;
        state_mut(list, object, module).status = if burned {
            FlammabilityStatus::Burned
        } else {
            FlammabilityStatus::Normal
        };
        list.objects[object].status &= !status_bit("AFLAME");
        list.objects[object].module_conditions &= !condition_bit("AFLAME");
    }
    Ok(calc_sleep_time(state_mut(list, object, module), now))
}
