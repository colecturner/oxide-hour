//! `BoneFXUpdate`: effects and object creation lists at a model's bones,
//! on timers, by body damage state.

use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::partition::real_to_int;
use crate::update::UPDATE_SLEEP_NONE;
use iron_dunes_core::random::Random;
use iron_dunes_data::fields::RandomVariable;
use iron_dunes_data::module::{BoneFxInfo, BoneFxUpdateModuleData, BONE_FX_MAX_BONES};
use std::io;

/// `BoneFXUpdate`'s logic timers: `m_nextFXFrame` and `m_nextOCLFrame`
/// (-1 for none) in the current body damage state, and `m_active`. The
/// particle systems' timers draw from the client random stream and only
/// start client effects, so they are not kept.
#[derive(Debug, Clone, PartialEq)]
pub struct BoneFx {
    pub active: bool,
    /// `m_curBodyState`: pristine as made, and only damage changes it (a
    /// health set from the map does not tell the damage modules).
    pub body_state: usize,
    pub next_fx_frame: [i32; BONE_FX_MAX_BONES],
    pub next_ocl_frame: [i32; BONE_FX_MAX_BONES],
}

impl Default for BoneFx {
    fn default() -> Self {
        Self {
            active: false,
            body_state: 0,
            next_fx_frame: [-1; BONE_FX_MAX_BONES],
            next_ocl_frame: [-1; BONE_FX_MAX_BONES],
        }
    }
}

/// `GameLogicRandomVariable::getValue` for the uniform delays these read
/// (a uniform one draws even when its bounds are equal).
fn logic_delay(random: &mut Random, delay: &RandomVariable) -> i32 {
    real_to_int(random.real_f32(delay.low, delay.high))
}

/// `initTimes`: the timers of the current state's slots that name a bone.
fn init_times(state: &mut BoneFx, data: &BoneFxUpdateModuleData, now: i32, random: &mut Random) {
    let s = state.body_state;
    let named = |info: &BoneFxInfo<_>| !info.bone_name.is_empty();
    for i in 0..BONE_FX_MAX_BONES {
        let fx = &data.fx_list[s][i];
        state.next_fx_frame[i] = if named(fx) {
            now + logic_delay(random, &fx.delay)
        } else {
            -1
        };
        let ocl = &data.ocl[s][i];
        state.next_ocl_frame[i] = if named(ocl) {
            now + logic_delay(random, &ocl.delay)
        } else {
            -1
        };
    }
}

/// `BoneFXDamage::onBodyDamageStateChange` with
/// `BoneFXUpdate::changeBodyDamageState`: the object's update takes the new
/// state and restarts its timers.
pub(crate) fn change_body_damage_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    new_state: usize,
) {
    let found =
        (0..list.objects[object].modules.len()).find_map(
            |module| match crate::upgrade::module_data(list, ctx, object, module) {
                Some(iron_dunes_data::module::ModuleData::BoneFXUpdate(d)) => Some((module, d)),
                _ => None,
            },
        );
    let Some((module, data)) = found else {
        return;
    };
    let now = ctx.frame as i32;
    let ModuleState::BoneFx(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("a BoneFXUpdate");
    };
    state.body_state = new_state;
    init_times(state, data, now, ctx.random);
}

/// `BoneFXUpdate::update`, every frame: on its first update it starts the
/// timers of the current state's slots that name a bone (`initTimes`;
/// in each slot the FX list's then the OCL's delay, from the logic random
/// stream), then runs each slot whose timer is due. An FX list at a bone
/// is the client's (it draws nothing from the logic stream); its timer
/// then restarts unless it plays only once, as an OCL's does.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &BoneFxUpdateModuleData,
) -> io::Result<u32> {
    let now = ctx.frame as i32;
    let ModuleState::BoneFx(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("a BoneFXUpdate");
    };
    let s = state.body_state;
    if !state.active {
        init_times(state, data, now, ctx.random);
        state.active = true;
    }
    for i in 0..BONE_FX_MAX_BONES {
        let ModuleState::BoneFx(state) = &mut list.objects[object].modules[module].state else {
            unreachable!("a BoneFXUpdate");
        };
        let next = state.next_fx_frame[i];
        if next != -1 && next <= now {
            let fx = &data.fx_list[s][i];
            state.next_fx_frame[i] = if fx.only_once {
                -1
            } else {
                now + logic_delay(ctx.random, &fx.delay)
            };
        }
        let next = state.next_ocl_frame[i];
        if next != -1 && next <= now {
            do_ocl_at_bone(list, ctx, object, data, s, i)?;
            let delay = data.ocl[s][i].only_once.then_some(-1);
            let next =
                delay.unwrap_or_else(|| now + logic_delay(ctx.random, &data.ocl[s][i].delay));
            let ModuleState::BoneFx(state) = &mut list.objects[object].modules[module].state else {
                unreachable!("a BoneFXUpdate");
            };
            state.next_ocl_frame[i] = next;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `doOCLAtBone`: as the last damage's type allows, at the bone. The bone
/// missing, retail's position stays as it started, the object's origin.
fn do_ocl_at_bone(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &BoneFxUpdateModuleData,
    state: usize,
    slot: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    if let Some(ModuleState::ActiveBody(body)) = o.body.map(|m| &o.modules[m].state) {
        if data.damage_ocl_types & (1u64 << body.last_damage_type) == 0 {
            return Ok(());
        }
    }
    let info = &data.ocl[state][slot];
    let bones = crate::art::pristine_bone_transforms(list, ctx, object, &info.bone_name, 0, 1)?;
    let local = bones.first().map_or([0.0; 3], |b| b.translation());
    let pos = crate::art::object_transform(list, ctx, object)?.transform_vector(local);
    crate::ocl::create_at(list, ctx, info.effect, object, pos, None, None)?;
    Ok(())
}
