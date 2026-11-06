// Based on EA's StructureToppleUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `StructureToppleUpdate`'s die side: a structure that loses all its hit
//! points waits a moment and then starts to fall. The falling frames are
//! not ported here.

use crate::body::DamageInfo;
use crate::object::{NewObjectContext, ObjectList};
use crate::upgrade::module_data;
use iron_dunes_data::module::StructureToppleUpdateModuleData;
use std::io;

const PI: f32 = std::f32::consts::PI;

/// `StructureTopplePhaseType`, in the order of `TheStructureTopplePhaseNames`
/// and the module data's list arrays.
pub(crate) const STPHASE_INITIAL: usize = 0;
/// Used by the falling update task.
#[allow(dead_code)]
pub(crate) const STPHASE_DELAY: usize = 1;
/// Used by the falling update task.
#[allow(dead_code)]
pub(crate) const STPHASE_FINAL: usize = 2;

/// `StructureToppleUpdate.h`'s `StructureToppleStateType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StructureToppleState {
    #[default]
    Standing,
    WaitingForToppleStart,
    Toppling,
    WaitingForDone,
    Done,
}

/// `StructureToppleUpdate`'s state, as its constructor leaves it.
#[derive(Debug, Clone, PartialEq)]
pub struct StructureTopple {
    pub topple_frame: u32,
    pub topple_direction: [f32; 2],
    pub state: StructureToppleState,
    pub topple_velocity: f32,
    /// `m_accumulatedAngle`: a little nudge in the right direction.
    pub accumulated_angle: f32,
    pub structural_integrity: f32,
    pub last_crushed_location: f32,
    pub next_burst_frame: i32,
    pub delay_burst_location: [f32; 3],
    /// `m_buildingHeight`, captured before death turns the geometry into
    /// rubble.
    pub building_height: f32,
}

impl StructureTopple {
    /// `StructureToppleUpdate`'s constructor: standing, its fields zeroed
    /// but for the accumulated angle's nudge and the next burst frame.
    pub(crate) fn new(building_height: f32) -> Self {
        Self {
            topple_frame: 0,
            topple_direction: [0.0; 2],
            state: StructureToppleState::Standing,
            topple_velocity: 0.0,
            accumulated_angle: 0.001,
            structural_integrity: 0.0,
            last_crushed_location: 0.0,
            next_burst_frame: -1,
            delay_burst_location: [0.0; 3],
            building_height,
        }
    }
}

impl Default for StructureTopple {
    fn default() -> Self {
        Self::new(0.0)
    }
}

fn structure_topple(list: &ObjectList, object: usize, module: usize) -> &StructureTopple {
    match &list.objects[object].modules[module].state {
        crate::module::ModuleState::StructureTopple(t) => t,
        _ => unreachable!("a StructureToppleUpdate module"),
    }
}

/// `UpdateModule::setWakeFrame` for this module, from outside its update.
fn set_wake(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    delay: u32,
) {
    let o = &list.objects[object];
    let phase = o.modules[module].update_phase(&ctx.things.templates[o.template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        crate::update::UpdateRef { object, module },
        ctx.frame,
        delay,
        phase,
    );
}

/// `StructureToppleUpdate::doPhaseStuff`: one or more of the phase's OCLs,
/// chosen without duplicates. The original requires `count <= listSize`;
/// a larger count would loop forever, so it is rejected as invalid data.
/// The OCLs are made at the target with no angle.
pub(crate) fn do_phase_stuff(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &StructureToppleUpdateModuleData,
    phase: usize,
    target: [f32; 3],
) -> io::Result<()> {
    let list_size = d.ocls[phase].len();
    if list_size == 0 {
        return Ok(());
    }
    let count = d.ocl_count[phase] as usize;
    if count > list_size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a StructureToppleUpdate OCL count ({count}) exceeds its list ({list_size})"),
        ));
    }
    let indices = crate::death::build_non_dup_random_index_list(ctx, list_size, count);
    for index in indices {
        crate::ocl::create_at(list, ctx, d.ocls[phase][index], object, target, None, None)?;
    }
    Ok(())
}

/// `StructureToppleUpdate::beginStructureTopple`: the topple frame, the
/// direction away from the attacker with a little randomness (or a random
/// one with no attacker), the script engine's direction override, the
/// delay-burst point at 90 percent of the average radius, the INITIAL
/// phase, then awake next frame.
fn begin_structure_topple(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &StructureToppleUpdateModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    let now = ctx.frame;
    let delay = ctx
        .random
        .inclusive_i32(d.min_topple_delay as i32, d.max_topple_delay as i32);
    let topple_frame = now.wrapping_add(delay as u32);

    let building_pos = list.objects[object].position;
    let attacker = info.source.filter(|&s| list.is_live(s));
    let topple_angle = match attacker {
        None => ctx.random.real_f32(0.0, 2.0 * PI),
        Some(attacker) => {
            let attacker_pos = list.objects[attacker].position;
            // The topple direction is opposite the direction fired from.
            let direction = [
                building_pos[0] - attacker_pos[0],
                building_pos[1] - attacker_pos[1],
            ];
            let mut angle = crate::terrain::to_angle(direction);
            // Give it a little randomness.
            angle += ctx.random.real_f32(-PI / 8.0, PI / 8.0);
            angle
        }
    };
    let mut direction = [topple_angle.cos(), topple_angle.sin()];
    // `adjustToppleDirection`: a named object's script direction wins.
    if !list.objects[object].name.is_empty() {
        if let Some(engine) = &list.scripts {
            if let Some(&to) = engine.topple_directions.get(&list.objects[object].name) {
                let len = f64::from(to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt() as f32;
                if len != 0.0 {
                    direction = [to[0] / len, to[1] / len];
                } else {
                    direction = [to[0], to[1]];
                }
            }
        }
    }

    let geometry = list.objects[object].geometry;
    let average_radius = (geometry.major_radius + geometry.minor_radius) / 2.0;
    let explosion_radius = average_radius * 0.90;
    // The delay burst uses the angle before the script override, as the
    // original does.
    let burst_x = building_pos[0] + explosion_radius * topple_angle.cos();
    let burst_y = building_pos[1] + explosion_radius * topple_angle.sin();
    let burst_z = crate::terrain::ground_height(ctx.terrain, burst_x, burst_y);

    // `doToppleStartFX`: its FX list is the client's; the INITIAL OCL is
    // logic and is made on death.
    do_phase_stuff(list, ctx, object, d, STPHASE_INITIAL, building_pos)?;

    // `GameClientRandomValue(MinToppleBurstDelay, MaxToppleBurstDelay)` has
    // no client stream here; the minimum is the deterministic stand-in.
    // Stock data defines no DELAY OCL, so no logic random draw is lost.
    let next_burst_frame = now.wrapping_add(d.min_topple_burst_delay) as i32;

    let state = match &mut list.objects[object].modules[module].state {
        crate::module::ModuleState::StructureTopple(t) => t,
        _ => unreachable!("a StructureToppleUpdate module"),
    };
    state.topple_frame = topple_frame;
    state.topple_direction = direction;
    state.delay_burst_location = [burst_x, burst_y, burst_z];
    state.next_burst_frame = next_burst_frame;
    state.state = StructureToppleState::WaitingForToppleStart;

    set_wake(list, ctx, object, module, crate::update::UPDATE_SLEEP_NONE);
    Ok(())
}

/// `StructureToppleUpdate::onDie`: an applicable death marks the object's
/// AI dead, deselects it (the client's) and begins the topple. A second
/// call after the module has started is a no-op; the original relies on
/// `Object::onDie` running once, which is the same observable behavior.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    info: &DamageInfo,
) -> io::Result<()> {
    let Some(iron_dunes_data::module::ModuleData::StructureToppleUpdate(d)) =
        module_data(list, ctx, object, module)
    else {
        unreachable!("a StructureToppleUpdate module");
    };
    if structure_topple(list, object, module).state != StructureToppleState::Standing {
        return Ok(());
    }
    if !crate::death::is_die_applicable(list, object, &d.die_mux, info) {
        return Ok(());
    }
    if let Some(ai) = crate::pathfind::ai_module(list, object) {
        crate::ai::mark_as_dead(list, ctx, object, ai);
    }
    begin_structure_topple(list, ctx, object, module, d, info)
}
