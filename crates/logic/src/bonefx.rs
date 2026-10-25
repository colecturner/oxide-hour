//! `BoneFXUpdate`: effects and object creation lists at a model's bones,
//! on timers, by body damage state.

use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::update::UPDATE_SLEEP_NONE;
use iron_dunes_core::fast_math::{fast_float2long_round, fast_float_trunc};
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
    /// `m_curBodyState`: pristine as made, and only damage, which is not
    /// dealt yet, changes it (a health set from the map does not tell the
    /// damage modules).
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

/// `REAL_TO_INT`.
fn real_to_int(value: f32) -> i32 {
    fast_float2long_round(fast_float_trunc(value))
}

/// `GameLogicRandomVariable::getValue` for the uniform delays these read
/// (a uniform one draws even when its bounds are equal).
fn logic_delay(random: &mut Random, delay: &RandomVariable) -> i32 {
    real_to_int(random.real_f32(delay.low, delay.high))
}

/// `BoneFXUpdate::update`, every frame: on its first update it starts the
/// timers of the current state's slots that name a bone (`initTimes`;
/// in each slot the FX list's then the OCL's delay, from the logic random
/// stream), then runs each slot whose timer is due. An FX list at a bone
/// is the client's (it draws nothing from the logic stream); its timer
/// then restarts unless it plays only once. Creating an OCL at a bone,
/// whose position is the model's, is not ported.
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
    let named = |info: &BoneFxInfo<_>| !info.bone_name.is_empty();
    if !state.active {
        for i in 0..BONE_FX_MAX_BONES {
            let fx = &data.fx_list[s][i];
            state.next_fx_frame[i] = if named(fx) {
                now + logic_delay(ctx.random, &fx.delay)
            } else {
                -1
            };
            let ocl = &data.ocl[s][i];
            state.next_ocl_frame[i] = if named(ocl) {
                now + logic_delay(ctx.random, &ocl.delay)
            } else {
                -1
            };
        }
        state.active = true;
    }
    for i in 0..BONE_FX_MAX_BONES {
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
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "creating an object creation list at a bone is not ported",
            ));
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}
