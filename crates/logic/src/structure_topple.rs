// Based on EA's StructureToppleUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `StructureToppleUpdate`: a structure that loses all its hit points
//! waits a moment, then falls over, crushing what lies beneath it.

use crate::body::DamageInfo;
use crate::object::{NewObjectContext, ObjectList};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::module_data;
use iron_dunes_data::module::StructureToppleUpdateModuleData;
use iron_dunes_data::weapon::WeaponTemplate;
use std::io;

const PI: f32 = std::f32::consts::PI;

/// `StructureTopplePhaseType`, in the order of `TheStructureTopplePhaseNames`
/// and the module data's list arrays.
pub(crate) const STPHASE_INITIAL: usize = 0;
pub(crate) const STPHASE_DELAY: usize = 1;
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

fn structure_topple_mut(
    list: &mut ObjectList,
    object: usize,
    module: usize,
) -> &mut StructureTopple {
    match &mut list.objects[object].modules[module].state {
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
    let mut direction = [
        iron_dunes_core::fast_math::x87_cos(topple_angle),
        iron_dunes_core::fast_math::x87_sin(topple_angle),
    ];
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
    // The source's `0.90` is a double literal, and retail multiplies by it
    // unrounded (`fmull` at 0x6bc7d5).
    let explosion_radius = (f64::from(average_radius) * 0.90) as f32;
    // The delay burst uses the angle before the script override, as the
    // original does.
    let burst_x =
        building_pos[0] + explosion_radius * iron_dunes_core::fast_math::x87_cos(topple_angle);
    let burst_y =
        building_pos[1] + explosion_radius * iron_dunes_core::fast_math::x87_sin(topple_angle);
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
/// AI dead, deselects it for every player and begins the topple. A second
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
    // `StructureToppleUpdate::onDie` deselects the object for every player
    // before beginning the topple
    // (`reference/ea-StructureToppleUpdate.cpp:203`).
    crate::dispatch::selection::deselect_object_from_all_players(list, ctx, object);
    begin_structure_topple(list, ctx, object, module, d, info)
}

/// `StructureToppleUpdate::doToppleDelayBurstFX`: the delay phase's OCLs at
/// the burst point. The FX list and the bone particle systems are the
/// client's.
fn do_topple_delay_burst_fx(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &StructureToppleUpdateModuleData,
) -> io::Result<()> {
    let target = structure_topple(list, object, module).delay_burst_location;
    do_phase_stuff(list, ctx, object, d, STPHASE_DELAY, target)
}

/// `StructureToppleUpdate::applyCrushingDamage`: once the building is
/// within `PI/6` of the ground, fire the crushing weapon along lines
/// perpendicular to the fall, 25 units apart, from the last place it
/// crushed up to the furthest point it can now reach. The last line is
/// always fired, even when it repeats one. Each line's centre also runs
/// the FINAL phase's OCLs, as the original does for its debris.
fn apply_crushing_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &StructureToppleUpdateModuleData,
    theta: f32,
) -> io::Result<()> {
    // `THETA_CEILING`: this weapon does no damage above the ceiling.
    const THETA_CEILING: f32 = PI / 6.0;
    // The spacing between weapon firing locations, perpendicular to the
    // direction the building is falling in.
    const WEAPON_SPACING_PERPENDICULAR: f32 = 25.0;
    if theta > THETA_CEILING {
        return Ok(());
    }
    let (orientation_angle, geometry) = {
        let building = &list.objects[object];
        (building.orientation, building.geometry)
    };
    let (topple_direction, last_crushed_location, building_height) = {
        let t = structure_topple(list, object, module);
        (
            t.topple_direction,
            t.last_crushed_location,
            t.building_height,
        )
    };
    let topple_angle = crate::terrain::to_angle(topple_direction);
    // The projection of the building's boundary along the fall direction.
    let angle = orientation_angle - topple_angle;
    let minor_component = geometry.minor_radius * iron_dunes_core::fast_math::x87_cos(angle);
    let major_component = geometry.major_radius * iron_dunes_core::fast_math::x87_sin(angle);
    let facing_width =
        (major_component * major_component + minor_component * minor_component).sqrt() / 2.0;

    // `findWeaponTemplate` keys the name even when no weapon has it.
    let weapons = ctx.weapons;
    let Some(key) = weapons.find(&d.crushing_weapon_name, ctx.name_keys) else {
        return Ok(());
    };
    let Some(wt) = weapons.get(key) else {
        return Ok(());
    };
    let max_distance = building_height * (1.0 - iron_dunes_core::fast_math::x87_sin(theta));
    let mut j = last_crushed_location;
    while j < max_distance {
        let jcos = j * iron_dunes_core::fast_math::x87_cos(topple_angle);
        let jsin = j * iron_dunes_core::fast_math::x87_sin(topple_angle);
        do_damage_line(
            list,
            ctx,
            object,
            d,
            wt,
            jcos,
            jsin,
            facing_width,
            topple_angle,
        )?;
        j += WEAPON_SPACING_PERPENDICULAR;
    }
    let jcos = max_distance * iron_dunes_core::fast_math::x87_cos(topple_angle);
    let jsin = max_distance * iron_dunes_core::fast_math::x87_sin(topple_angle);
    do_damage_line(
        list,
        ctx,
        object,
        d,
        wt,
        jcos,
        jsin,
        facing_width,
        topple_angle,
    )?;
    structure_topple_mut(list, object, module).last_crushed_location = j;
    Ok(())
}

/// `StructureToppleUpdate::doDamageLine`: fire the crushing weapon across
/// the building's face at 25-unit spacing, ending on its far edge, then run
/// the FINAL phase's OCLs at the line's centre. The FX lists are the
/// client's.
#[allow(clippy::too_many_arguments)]
fn do_damage_line(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &StructureToppleUpdateModuleData,
    wt: &WeaponTemplate,
    jcos: f32,
    jsin: f32,
    facing_width: f32,
    topple_angle: f32,
) -> io::Result<()> {
    // The spacing between weapon firing locations, parallel to the
    // direction the building is falling in.
    const WEAPON_SPACING_PARALLEL: f32 = 25.0;
    let mut i = -facing_width;
    while i < facing_width {
        let position = list.objects[object].position;
        let x = position[0] + jcos + i * iron_dunes_core::fast_math::x87_sin(topple_angle);
        let y = position[1] + jsin + i * iron_dunes_core::fast_math::x87_cos(topple_angle);
        let target = [x, y, crate::terrain::ground_height(ctx.terrain, x, y)];
        crate::weapon::fire_temp_weapon_at_position(list, ctx, object, wt, target)?;
        i += WEAPON_SPACING_PARALLEL;
    }
    let position = list.objects[object].position;
    let x = position[0] + jcos + facing_width * iron_dunes_core::fast_math::x87_sin(topple_angle);
    let y = position[1] + jsin + facing_width * iron_dunes_core::fast_math::x87_cos(topple_angle);
    let target = [x, y, crate::terrain::ground_height(ctx.terrain, x, y)];
    crate::weapon::fire_temp_weapon_at_position(list, ctx, object, wt, target)?;
    let position = list.objects[object].position;
    let x = position[0] + jcos;
    let y = position[1] + jsin;
    let target = [x, y, crate::terrain::ground_height(ctx.terrain, x, y)];
    do_phase_stuff(list, ctx, object, d, STPHASE_FINAL, target)
}

/// `StructureToppleUpdate::doToppleDoneStuff`: stop the building's BoneFX
/// timers, then stand it upright at its current z rotation and turn it
/// about z to the fall direction, so the rubble lies flat along the side
/// it fell toward.
fn do_topple_done_stuff(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    crate::bonefx::stop_all_bone_fx(list, ctx, object);
    let orig_angle = list.objects[object].orientation;
    crate::object::set_orientation(list, ctx, object, orig_angle)?;
    let delta = topple_angle_minus(
        structure_topple(list, object, module).topple_direction,
        orig_angle,
    );
    let mut xfrm = crate::art::object_transform(list, object);
    xfrm.pre_rotate_z_x87_sin(delta);
    crate::object::set_transform_matrix(list, ctx, object, &xfrm)
}

/// `m_toppleDirection.toAngle() - origAngle` as `doToppleDoneStuff`
/// compiles it (`0x6baacd`-`0x6bab71`): `Coord3D::toAngle` is inlined, so
/// the CRT `acos` result stays on the x87 stack at its 64-bit significand
/// and the subtraction rounds the exact difference once to `Real` (the
/// precision control is single), instead of rounding the angle first.
fn topple_angle_minus(direction: [f32; 2], angle: f32) -> f32 {
    use iron_dunes_core::fast_math::{x87_acos_ext, x87_round_to_f32, X87Dd};
    let [x, y] = direction;
    let len = (x * x + y * y).sqrt();
    if len == 0.0 {
        return 0.0 - angle;
    }
    let c = (x / len).clamp(-1.0, 1.0);
    let mut value = x87_acos_ext(c);
    if y < 0.0 {
        value = value.neg();
    }
    let diff = value.sub(X87Dd::from_f64(f64::from(angle)));
    x87_round_to_f32(diff.hi, diff.lo)
}

/// `StructureToppleUpdate::update`: wait for the drawn topple frame while
/// scheduling the purely-visual delay bursts, then accelerate the fall as
/// the structural integrity decays, crush what is beneath it, run the FINAL
/// phase and flatten the rubble at `PI/2`. The model conditions, the body
/// particle systems and the FX lists are the client's. The burst interval
/// uses `MinToppleBurstDelay` because there is no client random stream; the
/// DELAY phase's own OCLs still draw from the logic stream when present.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &StructureToppleUpdateModuleData,
) -> io::Result<u32> {
    // `TOPPLE_ACCELERATION_FACTOR`.
    const TOPPLE_ACCELERATION_FACTOR: f32 = 0.02;
    if structure_topple(list, object, module).state == StructureToppleState::Standing {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let now = ctx.frame;
    if structure_topple(list, object, module).state == StructureToppleState::WaitingForToppleStart {
        if now >= structure_topple(list, object, module).next_burst_frame as u32 {
            do_topple_delay_burst_fx(list, ctx, object, module, d)?;
            // `GameClientRandomValue(MinToppleBurstDelay,
            // MaxToppleBurstDelay)` has no client stream here; the minimum
            // is the deterministic stand-in.
            let next = now.wrapping_add(d.min_topple_burst_delay) as i32;
            structure_topple_mut(list, object, module).next_burst_frame = next;
        }
        if now >= structure_topple(list, object, module).topple_frame {
            let t = structure_topple_mut(list, object, module);
            t.state = StructureToppleState::Toppling;
            t.structural_integrity = d.structural_integrity;
        }
    }
    if structure_topple(list, object, module).state == StructureToppleState::Toppling {
        let (accumulated_angle, mut topple_velocity, mut structural_integrity) = {
            let t = structure_topple(list, object, module);
            (
                t.accumulated_angle,
                t.topple_velocity,
                t.structural_integrity,
            )
        };
        let topple_acceleration = TOPPLE_ACCELERATION_FACTOR
            * (iron_dunes_core::fast_math::x87_sin(accumulated_angle)
                * (1.0 - structural_integrity));
        topple_velocity += topple_acceleration;
        // A structural integrity below zero makes no sense.
        if structural_integrity > 0.0 {
            structural_integrity *= d.structural_decay;
            if structural_integrity < 0.0 {
                structural_integrity = 0.0;
            }
        }
        // doAngleFX(accumulated, accumulated + velocity) is the client's.
        let accumulated_angle = accumulated_angle + topple_velocity;
        {
            let t = structure_topple_mut(list, object, module);
            t.topple_velocity = topple_velocity;
            t.structural_integrity = structural_integrity;
            t.accumulated_angle = accumulated_angle;
        }
        apply_crushing_damage(list, ctx, object, module, d, PI / 2.0 - accumulated_angle)?;
        if accumulated_angle >= PI / 2.0 {
            {
                let t = structure_topple_mut(list, object, module);
                t.topple_velocity -= t.accumulated_angle - PI / 2.0;
                t.accumulated_angle = PI / 2.0;
                t.state = StructureToppleState::WaitingForDone;
            }
            // `applyCrushingDamage(0.0)`, then the FINAL phase at the
            // building. The done FX is the client's.
            apply_crushing_damage(list, ctx, object, module, d, 0.0)?;
            let target = list.objects[object].position;
            do_phase_stuff(list, ctx, object, d, STPHASE_FINAL, target)?;
            structure_topple_mut(list, object, module).topple_frame = ctx.frame;
        }
        if now >= structure_topple(list, object, module).next_burst_frame as u32 {
            do_topple_delay_burst_fx(list, ctx, object, module, d)?;
            let next = now.wrapping_add(d.min_topple_burst_delay) as i32;
            structure_topple_mut(list, object, module).next_burst_frame = next;
        }
        let mut xfrm = crate::art::object_transform(list, object);
        let t = structure_topple(list, object, module);
        xfrm.pre_rotate_x(-t.topple_velocity * t.topple_direction[1]);
        xfrm.pre_rotate_y(t.topple_velocity * t.topple_direction[0]);
        crate::object::set_transform_matrix(list, ctx, object, &xfrm)?;
    }
    if structure_topple(list, object, module).state == StructureToppleState::WaitingForDone
        && structure_topple(list, object, module).topple_frame <= ctx.frame
    {
        // The model conditions and the body particle systems are the
        // client's.
        do_topple_done_stuff(list, ctx, object, module)?;
        structure_topple_mut(list, object, module).state = StructureToppleState::Done;
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    Ok(UPDATE_SLEEP_NONE)
}

#[cfg(test)]
mod tests {
    use super::topple_angle_minus;
    use crate::art::Matrix3D;

    /// Retail Golden frame 57422: TallTower02 (68) finished toppling at
    /// orientation `0x40097703` toward `(0xBF5848FB, 0xBF08F491)`. Retail's
    /// rubble transform (CRC `A96343AB`) turns by `0xC0973329`, the acos
    /// minus the orientation rounded once; rounding the topple angle to
    /// `Real` first gives `0xC097332A` and a matrix several ULPs off.
    #[test]
    fn the_rubble_turns_by_the_unrounded_topple_angle() {
        let f = f32::from_bits;
        let delta = topple_angle_minus([f(0xBF58_48FB), f(0xBF08_F491)], f(0x4009_7703));
        assert_eq!(delta.to_bits(), 0xC097_3329);
        let mut m = Matrix3D([
            [f(0xBF0B_ABC4), f(0xBF56_8A9B), 0.0, f(0x4535_4000)],
            [f(0x3F56_8A9B), f(0xBF0B_ABC4), 0.0, f(0x44B2_C000)],
            [0.0, 0.0, 1.0, f(0x4070_0000)],
        ]);
        m.pre_rotate_z_x87_sin(delta);
        let bits = |r: usize, c: usize| m.0[r][c].to_bits();
        assert_eq!(
            [bits(0, 0), bits(0, 1), bits(1, 0), bits(1, 1)],
            [0xBF58_48F9, 0x3F08_F495, 0xBF08_F495, 0xBF58_48F9]
        );
    }
}
