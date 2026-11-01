// Based on EA's SlowDeathBehavior.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SlowDeathBehavior`: a dying object picks one of its slow deaths by
//! their probabilities, sinks, runs each phase's effects, and is destroyed
//! at the end. The level of detail's scale for slow deaths is taken as 1;
//! the effects and model conditions are the client's. The jet, helicopter, battle bus and neutron missile
//! slow deaths are not ported.
use crate::body::{self, wake_module, DamageInfo};
use crate::death::is_die_applicable;
use crate::destroy::destroy_object;
use crate::game_logic::is_kind_of;
use crate::module::{slow_death, ModuleKind, ModuleState};
use crate::object::{set_orientation, set_position, NewObjectContext, ObjectList};
use crate::physics::{apply_force, physics_module, ALLOW_BOUNCE, ALLOW_TO_FALL};
use crate::properties::set_disabled;
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::module_data;
use iron_dunes_data::module::{SlowDeathBehaviorModuleData, DISABLED_HELD};
use std::io;

const SLOW_DEATH_ACTIVATED: u32 = 1 << 0;
const MIDPOINT_EXECUTED: u32 = 1 << 1;
const FLUNG_INTO_AIR: u32 = 1 << 2;
const BOUNCED: u32 = 1 << 3;

/// `BEGIN_MIDPOINT_RATIO` and `END_MIDPOINT_RATIO`.
const BEGIN_MIDPOINT_RATIO: f32 = 0.35;
const END_MIDPOINT_RATIO: f32 = 0.65;

/// `SDPHASE_INITIAL`, `SDPHASE_MIDPOINT` and `SDPHASE_FINAL`.
const PHASE_INITIAL: usize = 0;
const PHASE_MIDPOINT: usize = 1;
const PHASE_FINAL: usize = 2;

/// What `attemptDamage` reports of a `DamageInfo`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DamageOut {
    /// `m_actualDamageDealt`.
    pub dealt: f32,
    /// `m_actualDamageClipped`.
    pub clipped: f32,
}

/// `SlowDeathBehavior`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SlowDeathState {
    pub flags: u32,
    pub sink_frame: u32,
    pub midpoint_frame: u32,
    pub destruction_frame: u32,
}

fn unsupported(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

fn state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut SlowDeathState {
    match &mut list.objects[object].modules[module].state {
        ModuleState::SlowDeath(state) => state,
        _ => unreachable!("a SlowDeathBehavior"),
    }
}

/// `getProbabilityModifier`: a more spectacular death for more overkill,
/// at least 1. The float to integer conversion of no maximum health's NaN
/// is the x87's, the lowest integer.
fn probability_modifier(
    list: &ObjectList,
    object: usize,
    data: &SlowDeathBehaviorModuleData,
    out: DamageOut,
) -> i32 {
    let overkill_damage = (out.dealt - out.clipped) as i32;
    let percent = overkill_damage as f32 / body::max_health(&list.objects[object]);
    let modifier = percent * data.modifier_bonus_per_overkill_percent;
    let modifier = if modifier.is_nan() {
        i32::MIN
    } else {
        modifier as i32
    };
    data.probability_modifier.wrapping_add(modifier).max(1)
}

/// `calcRandomForce`: a random direction, pitch and size, as a scaled
/// matrix's rotations about Z and Y would leave its X vector.
fn calc_random_force(
    ctx: &mut NewObjectContext<'_>,
    min_mag: f32,
    max_mag: f32,
    min_pitch: f32,
    max_pitch: f32,
) -> [f32; 3] {
    use std::f32::consts::PI;
    let angle = ctx.random.real_f32(-PI, PI);
    let pitch = ctx.random.real_f32(min_pitch, max_pitch);
    let mag = ctx.random.real_f32(min_mag, max_mag);
    let (s, c) = angle.sin_cos();
    let (x, y) = (c * mag, s * mag);
    let (s, c) = (-pitch).sin_cos();
    [c * x, c * y, -s * mag]
}

/// `beginSlowDeath`: once; its frames are drawn from the data, a flung
/// object leaves the ground and takes its force at once, and the others
/// sleep until the first of the frames. A held slave would be set free
/// first, which is not ported.
fn begin_slow_death(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &SlowDeathBehaviorModuleData,
) -> io::Result<()> {
    if state_mut(list, object, module).flags & SLOW_DEATH_ACTIVATED != 0 {
        return Ok(());
    }
    let hulk = is_kind_of(&ctx.things.templates[list.objects[object].template], "HULK");
    let (mut sink_frame, mut midpoint_frame, mut destruction_frame) = if hulk
        && list.hulk_max_lifetime_override != -1
    {
        // Scripts don't want hulks around, so they start sinking at once.
        (1, 16, 31)
    } else {
        let sink = d.sink_delay + ctx.random.inclusive_i32(0, d.sink_delay_variance as i32) as u32;
        let destruction = d.destruction_delay
            + ctx
                .random
                .inclusive_i32(0, d.destruction_delay_variance as i32) as u32;
        let midpoint = ctx.random.inclusive_i32(
            (BEGIN_MIDPOINT_RATIO * destruction as f32) as i32,
            (END_MIDPOINT_RATIO * destruction as f32) as i32,
        ) as u32;
        (sink, midpoint, destruction)
    };
    let now = ctx.frame;
    let mut flags = SLOW_DEATH_ACTIVATED;
    if d.fling_force > 0.0 {
        let o = &list.objects[object];
        let thing = &ctx.things.templates[o.template];
        if o.disabled_mask & (1 << DISABLED_HELD) != 0
            && o.modules.iter().any(|m| match m.kind {
                ModuleKind::Behavior(i) => thing.behavior_modules[i].name == b"SlavedUpdate",
                ModuleKind::Helper(_) => false,
            })
        {
            return Err(unsupported(
                "a held slave flung by its slow death is not ported".to_owned(),
            ));
        }
        if let Some(physics) = physics_module(list, ctx, object) {
            const MIN_ALTITUDE: f32 = 1.0;
            let mut pos = list.objects[object].position;
            if pos[2] - ground_height(ctx.terrain, pos[0], pos[1]) < MIN_ALTITUDE {
                pos[2] += MIN_ALTITUDE;
                set_position(list, ctx, object, pos)?;
            }
            let force = calc_random_force(
                ctx,
                d.fling_force,
                d.fling_force + d.fling_force_variance,
                d.fling_pitch,
                d.fling_pitch + d.fling_pitch_variance,
            );
            let ModuleState::Physics(p) = &mut list.objects[object].modules[physics].state else {
                unreachable!("a physics module");
            };
            p.flags |= ALLOW_TO_FALL;
            apply_force(list, ctx, object, physics, force);
            let ModuleState::Physics(p) = &mut list.objects[object].modules[physics].state else {
                unreachable!("a physics module");
            };
            p.extra_bounciness = -1.0;
            p.extra_friction = -3.0 * (1.0 / 30.0);
            p.flags |= ALLOW_BOUNCE;
            set_orientation(list, ctx, object, force[1].atan2(force[0]))?;
            flags |= FLUNG_INTO_AIR;
        }
        wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
    } else {
        let wake = sink_frame.min(destruction_frame).min(midpoint_frame);
        wake_module(list, ctx, object, module, wake);
    }
    sink_frame += now;
    destruction_frame += now;
    midpoint_frame += now;
    *state_mut(list, object, module) = SlowDeathState {
        flags,
        sink_frame,
        midpoint_frame,
        destruction_frame,
    };
    do_phase_stuff(list, ctx, object, d, PHASE_INITIAL)
}

/// `doPhaseStuff`: a random one of each of the phase's lists. The effects
/// are the client's.
fn do_phase_stuff(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &SlowDeathBehaviorModuleData,
    phase: usize,
) -> io::Result<()> {
    if d.mask_of_loaded_effects == 0 {
        return Ok(());
    }
    let size = d.fx[phase].len();
    if size > 0 {
        ctx.random.inclusive_i32(0, size as i32 - 1);
    }
    let size = d.ocls[phase].len();
    if size > 0 {
        let index = ctx.random.inclusive_i32(0, size as i32 - 1) as usize;
        crate::ocl::create(list, ctx, d.ocls[phase][index], object, None, 0)?;
    }
    let size = d.weapons[phase].len();
    if size > 0 {
        let index = ctx.random.inclusive_i32(0, size as i32 - 1) as usize;
        if let Some(key) = d.weapons[phase][index] {
            let weapons = ctx.weapons;
            let template = weapons.get(key).expect("a weapon's template");
            crate::weapon::fire_temp_weapon_at_self(list, ctx, object, template)?;
        }
    }
    Ok(())
}

/// `update`: while flung, its frames wait for it to land, and a tree it
/// hit on the way down snags it. It sinks once past its sink frame, held
/// so that physics leaves it be, and the phases run at their frames.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &SlowDeathBehaviorModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    let above_terrain = |list: &ObjectList, ctx: &NewObjectContext<'_>| {
        let [x, y, z] = list.objects[object].position;
        z - ground_height(ctx.terrain, x, y) > 0.0
    };
    let state = *state_mut(list, object, module);
    if state.flags & FLUNG_INTO_AIR != 0 && state.flags & BOUNCED == 0 {
        let state = state_mut(list, object, module);
        state.sink_frame += 1;
        state.midpoint_frame += 1;
        state.destruction_frame += 1;
        if !above_terrain(list, ctx) {
            state_mut(list, object, module).flags |= BOUNCED;
        }
        let tree = physics_module(list, ctx, object)
            .and_then(|p| match &list.objects[object].modules[p].state {
                ModuleState::Physics(p) => list.find(p.last_collidee),
                _ => None,
            })
            .filter(|&t| is_kind_of(&ctx.things.templates[list.objects[t].template], "SHRUBBERY"));
        if tree.is_some() {
            set_disabled(list, object, DISABLED_HELD, ctx);
            let mut pos = list.objects[object].position;
            pos[2] -= d.sink_rate * 50.0;
            set_position(list, ctx, object, pos)?;
            if !above_terrain(list, ctx) {
                destroy_object(list, ctx, object)?;
            }
        }
    }
    let state = *state_mut(list, object, module);
    if now >= state.sink_frame && d.sink_rate > 0.0 {
        set_disabled(list, object, DISABLED_HELD, ctx);
        let mut pos = list.objects[object].position;
        pos[2] -= d.sink_rate;
        set_position(list, ctx, object, pos)?;
    }
    if now >= state.midpoint_frame && state.flags & MIDPOINT_EXECUTED == 0 {
        do_phase_stuff(list, ctx, object, d, PHASE_MIDPOINT)?;
        state_mut(list, object, module).flags |= MIDPOINT_EXECUTED;
    }
    if now >= state.destruction_frame {
        do_phase_stuff(list, ctx, object, d, PHASE_FINAL)?;
        destroy_object(list, ctx, object)?;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `onDie`: unless another slow death's AI has already handled it, the AI
/// is marked dead, and the applicable slow deaths are rolled among by their
/// probabilities. (Without an AI, each of them rolls in turn.) Picking one
/// of the other kinds of slow death is not ported.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &SlowDeathBehaviorModuleData,
    info: &DamageInfo,
    out: DamageOut,
) -> io::Result<()> {
    if !is_die_applicable(list, object, &d.die_mux, info) {
        return Ok(());
    }
    if let Some(ai) = crate::pathfind::ai_module(list, object) {
        if crate::ai::ai(list, object, ai).is_ai_dead {
            return Ok(());
        }
        crate::ai::mark_as_dead(list, ctx, object, ai);
    }
    let candidates: Vec<(usize, i32)> = (0..list.objects[object].modules.len())
        .filter_map(|m| {
            let data = module_data(list, ctx, object, m).and_then(slow_death)?;
            is_die_applicable(list, object, &data.die_mux, info)
                .then(|| (m, probability_modifier(list, object, data, out)))
        })
        .collect();
    let total: i32 = candidates.iter().map(|c| c.1).sum();
    let mut roll = ctx.random.inclusive_i32(1, total);
    for (m, modifier) in candidates {
        roll -= modifier;
        if roll <= 0 {
            let thing = &ctx.things.templates[list.objects[object].template];
            let ModuleKind::Behavior(i) = list.objects[object].modules[m].kind else {
                unreachable!("a behavior module");
            };
            let nugget = &thing.behavior_modules[i];
            if nugget.name != b"SlowDeathBehavior" {
                return Err(unsupported(format!(
                    "{}'s beginSlowDeath is not ported",
                    String::from_utf8_lossy(&nugget.name)
                )));
            }
            let picked = module_data(list, ctx, object, m)
                .and_then(slow_death)
                .expect("slow death data");
            return begin_slow_death(list, ctx, object, m, picked);
        }
    }
    Ok(())
}
