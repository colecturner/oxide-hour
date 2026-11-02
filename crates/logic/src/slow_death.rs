// Based on EA's SlowDeathBehavior.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SlowDeathBehavior`: a dying object picks one of its slow deaths by
//! their probabilities, sinks, runs each phase's effects, and is destroyed
//! at the end. The level of detail's scale for slow deaths is taken as 1;
//! the effects and model conditions are the client's. The helicopter's
//! spiral down is ported; the jet, battle bus and neutron missile slow
//! deaths are not.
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
use iron_dunes_data::module::{
    HelicopterSlowDeathBehaviorModuleData, ModuleData, SlowDeathBehaviorModuleData, DISABLED_HELD,
};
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
    /// `HelicopterSlowDeathBehavior`'s own.
    pub helicopter: HelicopterState,
}

/// `HelicopterSlowDeathBehavior`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HelicopterState {
    /// `m_orbitDirection`: `ORBIT_DIRECTION_LEFT`, 1, or right, -1.
    pub orbit_direction: i32,
    pub forward_angle: f32,
    pub forward_speed: f32,
    /// Radians a frame.
    pub self_spin: f32,
    pub self_spin_towards_max: bool,
    pub last_self_spin_update_frame: u32,
    /// Frames left until the blade flies off.
    pub blade_fly_off_frame: u32,
    pub hit_ground_frame: u32,
}

/// `ORBIT_DIRECTION_LEFT`.
const ORBIT_DIRECTION_LEFT: i32 = 1;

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
/// sleep until the first of the frames. A held slave is set free first.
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
        // A held one (a Stinger soldier, say) is set free to fly by itself.
        if list.objects[object].disabled_mask & (1 << DISABLED_HELD) != 0 {
            crate::spawn::slaved_update_on_slaver_die(list, ctx, object);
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
    let helicopter = state_mut(list, object, module).helicopter;
    *state_mut(list, object, module) = SlowDeathState {
        flags,
        sink_frame,
        midpoint_frame,
        destruction_frame,
        helicopter,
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
            match module_data(list, ctx, object, m) {
                Some(ModuleData::SlowDeath(picked)) => {
                    return begin_slow_death(list, ctx, object, m, picked);
                }
                Some(ModuleData::HelicopterSlowDeath(picked)) => {
                    return begin_helicopter_slow_death(list, ctx, object, m, picked);
                }
                _ => {}
            }
            let thing = &ctx.things.templates[list.objects[object].template];
            let ModuleKind::Behavior(i) = list.objects[object].modules[m].kind else {
                unreachable!("a behavior module");
            };
            return Err(unsupported(format!(
                "{}'s beginSlowDeath is not ported",
                String::from_utf8_lossy(&thing.behavior_modules[i].name)
            )));
        }
    }
    Ok(())
}

/// `HelicopterSlowDeathBehavior::beginSlowDeath`: the base's, then a
/// frame for the blade to fly off, a spiral to the left from where it
/// faces at the forward speed, spinning at the least; its locomotor lifts
/// less than gravity and brakes no more than allowed. The sound and the
/// attached smoke are the client's.
fn begin_helicopter_slow_death(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &HelicopterSlowDeathBehaviorModuleData,
) -> io::Result<()> {
    begin_slow_death(list, ctx, object, module, &d.slow_death)?;
    let blade = ctx
        .random
        .real_f32(d.min_blade_fly_off_delay, d.max_blade_fly_off_delay) as u32;
    let forward_angle = list.objects[object].orientation;
    let h = &mut state_mut(list, object, module).helicopter;
    h.blade_fly_off_frame = blade;
    h.orbit_direction = ORBIT_DIRECTION_LEFT;
    h.forward_angle = forward_angle;
    h.forward_speed = d.spiral_orbit_forward_speed;
    h.self_spin = d.min_self_spin;
    h.self_spin_towards_max = true;
    let Some(ai) = crate::pathfind::ai_module(list, object) else {
        return Ok(());
    };
    let lift = -ctx.minefield.gravity * (1.0 - d.fall_how_fast);
    let state = crate::ai::ai_mut(list, object, ai);
    if let Some(current) = state.current_locomotor {
        let locomotor = &mut state.locomotor_set.locomotors[current];
        locomotor.max_lift = lift;
        locomotor.max_braking = d.max_braking;
    }
    Ok(())
}

/// `HelicopterSlowDeathBehavior::update`: the base's; then, until it hits
/// the ground, it spins about itself (the spin ping-ponging between its
/// least and most), is pushed along its spiral, and in time throws its
/// blade (and a veteran's pilot). Once on the ground of its highest layer
/// (or in a tree) it is held; a while later it blows up into its rubble.
/// The effects are the client's.
pub(crate) fn update_helicopter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &HelicopterSlowDeathBehaviorModuleData,
) -> io::Result<u32> {
    update(list, ctx, object, module, &d.slow_death)?;
    let state = *state_mut(list, object, module);
    if state.flags & SLOW_DEATH_ACTIVATED == 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let now = ctx.frame;
    let mut h = state.helicopter;
    if h.hit_ground_frame == 0 {
        let mut transform = crate::art::object_transform(list, object);
        transform.pre_rotate_z(h.self_spin * h.orbit_direction as f32);
        crate::object::set_transform_matrix(list, ctx, object, &transform)?;
        if d.self_spin_update_delay != 0.0
            && now.wrapping_sub(h.last_self_spin_update_frame) as f32 > d.self_spin_update_delay
        {
            if h.self_spin_towards_max {
                h.self_spin += d.self_spin_update_amount / 30.0;
                if h.self_spin > d.max_self_spin {
                    h.self_spin = d.max_self_spin;
                    h.self_spin_towards_max = false;
                }
            } else {
                h.self_spin -= d.self_spin_update_amount / 30.0;
                if h.self_spin < d.min_self_spin {
                    h.self_spin = d.min_self_spin;
                    h.self_spin_towards_max = true;
                }
            }
            h.last_self_spin_update_frame = now;
        }
        let force = [
            h.forward_angle.cos() * h.forward_speed,
            h.forward_angle.sin() * h.forward_speed,
            0.0,
        ];
        crate::physics::apply_motive_force_of(list, ctx, object, force);
        h.forward_angle += d.spiral_orbit_turn_rate * h.orbit_direction as f32;
        h.forward_speed *= d.spiral_orbit_forward_speed_damping;
        state_mut(list, object, module).helicopter = h;
        if h.blade_fly_off_frame > 0 {
            h.blade_fly_off_frame -= 1;
            state_mut(list, object, module).helicopter = h;
            if h.blade_fly_off_frame == 0 {
                // The bone through the drawable's transform; without the
                // bone, its position is taken as the bone's.
                let bones =
                    crate::art::pristine_bone_transforms(list, ctx, object, &d.blade_bone, 0, 1)?;
                let blade = bones
                    .first()
                    .map_or(list.objects[object].position, |b| b.translation());
                let blade = crate::art::object_transform(list, object).transform_vector(blade);
                crate::ocl::create_at(list, ctx, d.ocl_blade, object, blade, None, None)?;
                if d.ocl_eject_pilot.is_some() && list.objects[object].veterancy_level > 0 {
                    crate::ocl::create(list, ctx, d.ocl_eject_pilot, object, None, 0)?;
                }
            }
        }
    }
    let tree = h.hit_ground_frame == 0
        && physics_module(list, ctx, object)
            .and_then(|p| match &list.objects[object].modules[p].state {
                ModuleState::Physics(p) => list.find(p.last_collidee),
                _ => None,
            })
            .is_some_and(|t| {
                is_kind_of(&ctx.things.templates[list.objects[t].template], "SHRUBBERY")
            });
    if h.hit_ground_frame == 0 {
        let [x, y, z] = list.objects[object].position;
        let layer = crate::ai::highest_layer_for_destination(list, ctx, [x, y, 99999.0])?;
        crate::object::set_layer(list, ctx, object, layer)?;
        let ground = crate::ai::layer_height(list, ctx, x, y, layer)?;
        if z <= ground + 1.0 || tree {
            h.hit_ground_frame = now;
            state_mut(list, object, module).helicopter = h;
            crate::ocl::create(list, ctx, d.ocl_hit_ground, object, None, 0)?;
            set_disabled(list, object, DISABLED_HELD, ctx);
            list.objects[object].module_conditions |= crate::art::condition_bit("SPECIAL_DAMAGED");
        }
    }
    if h.hit_ground_frame != 0
        && now.wrapping_sub(h.hit_ground_frame) as f32 > d.delay_from_ground_to_final_death
    {
        crate::ocl::create(list, ctx, d.ocl_final_blow_up, object, None, 0)?;
        let Some(template) = ctx.things.find_index(&d.final_rubble_object) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "no FinalRubbleObject {}",
                    String::from_utf8_lossy(&d.final_rubble_object)
                ),
            ));
        };
        let team = list.objects[object].team;
        let rubble = crate::object::new_object(list, ctx, template, Some(team), 0)?;
        let transform = crate::art::object_transform(list, object);
        crate::object::set_transform_matrix(list, ctx, rubble, &transform)?;
        destroy_object(list, ctx, object)?;
    }
    Ok(UPDATE_SLEEP_NONE)
}
