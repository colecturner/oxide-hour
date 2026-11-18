// Based on EA's Locomotor.cpp, AIPathfind.cpp and PhysicsUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A locomotor moving its object toward a point
//! (`Locomotor::locoUpdate_moveTowardsPosition`): it turns the object
//! and pushes it with motive forces, which physics then integrates.
use super::{ai, ai_mut, apply_motive_force, handle_behavior_z, template};
use crate::art::mul_x87_f32;
use crate::art::Matrix3D;
use crate::body::damage_state;
use crate::game_logic::is_kind_of;
use crate::locomotor::{
    surface, Locomotor, ALLOW_INVALID_POSITION, CLIMBING, DOING_THREE_POINT_TURN,
    DONUT_TIME_DELAY_FRAMES, IS_BRAKING, MAINTAIN_POS_IS_VALID, MOVING_BACKWARDS,
    NO_SLOW_DOWN_AS_APPROACHING_DEST, OFFSET_INCREASING, OVER_WATER, PRECISE_Z_POS, ULTRA_ACCURATE,
};
use crate::minefield::bounding_circle_radius;
use crate::module::ModuleState;
use crate::object::{
    set_orientation, set_position, set_transform_matrix, NewObjectContext, ObjectList, LAYER_GROUND,
};
use crate::partition::real_to_int_floor;
use crate::pathfind::{valid_surfaces_for_cell_type, PATHFIND_CELL_SIZE_F};
use crate::physics::{physics_module, unit_direction_2d, Physics, IS_STUNNED};
use crate::projectile::{build_transform_matrix, normalize, normalize_out_of_line};
use crate::terrain::ground_height;
use iron_dunes_data::locomotor::APPEARANCE_NAMES;
use iron_dunes_map::map_object::normalize_angle;
use std::io;

/// `OBJECT_STATUS_BRAKING` and `OBJECT_STATUS_DECK_HEIGHT_OFFSET`.
const OBJECT_STATUS_BRAKING: u128 = 1 << 15;
const OBJECT_STATUS_DECK_HEIGHT_OFFSET: u128 = 1 << 29;

/// `MAX_BRAKING_FACTOR`.
const MAX_BRAKING_FACTOR: f32 = 5.0;

/// `PI` (`BaseType.h`).
const PI: f32 = std::f32::consts::PI;
/// `BIGNUM` (`always.h`).
const BIGNUM: f32 = 99999.0;
/// `isNearlyZero`'s `TINY_EPSILON`.
const TINY_EPSILON: f32 = 0.001;

/// `PhysicsTurningType`.
pub const TURN_NONE: i8 = 0;
pub const TURN_NEGATIVE: i8 = -1;
pub const TURN_POSITIVE: i8 = 1;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: f32 = 30.0;

/// `IS_CONDITION_BETTER` against `m_movementPenaltyDamageState`.
fn is_condition_better(ctx: &NewObjectContext<'_>, damage: u8) -> bool {
    damage < ctx.minefield.movement_penalty_damage_state
}

/// `Locomotor::getMaxSpeedForCondition`.
pub(crate) fn max_speed(ctx: &NewObjectContext<'_>, locomotor: &Locomotor, damage: u8) -> f32 {
    let t = template(ctx, locomotor);
    let speed = if is_condition_better(ctx, damage) {
        t.max_speed
    } else {
        t.max_speed_damaged
    };
    speed.min(locomotor.max_speed)
}

/// `Locomotor::getMaxLift`.
pub(super) fn max_lift(ctx: &NewObjectContext<'_>, locomotor: &Locomotor, damage: u8) -> f32 {
    let t = template(ctx, locomotor);
    let lift = if is_condition_better(ctx, damage) {
        t.lift
    } else {
        t.lift_damaged
    };
    lift.min(locomotor.max_lift)
}

/// `stdAngleDiff`.
pub(super) fn std_angle_diff(a1: f32, a2: f32) -> io::Result<f32> {
    iron_dunes_map::map_object::normalize_angle(a1 - a2)
}

/// `Locomotor::getMaxTurnRate`: twice as fast ultra-accurate.
pub(super) fn max_turn_rate(ctx: &NewObjectContext<'_>, locomotor: &Locomotor, damage: u8) -> f32 {
    let t = template(ctx, locomotor);
    let mut turn = if is_condition_better(ctx, damage) {
        t.max_turn_rate
    } else {
        t.max_turn_rate_damaged
    };
    if turn > locomotor.max_turn_rate {
        turn = locomotor.max_turn_rate;
    }
    if locomotor.flags & ULTRA_ACCURATE != 0 {
        turn *= 2.0;
    }
    turn
}

/// `Locomotor::getMaxAcceleration`.
fn max_acceleration(ctx: &NewObjectContext<'_>, locomotor: &Locomotor, damage: u8) -> f32 {
    let t = template(ctx, locomotor);
    let accel = if is_condition_better(ctx, damage) {
        t.acceleration
    } else {
        t.acceleration_damaged
    };
    accel.min(locomotor.max_accel)
}

/// `Locomotor::getBraking`.
fn braking(ctx: &NewObjectContext<'_>, locomotor: &Locomotor) -> f32 {
    template(ctx, locomotor).braking.min(locomotor.max_braking)
}

/// `PhysicsBehavior::getVelocityMagnitude` of an object's physics module.
pub(super) fn velocity_magnitude_of(list: &mut ObjectList, object: usize, p: usize) -> f32 {
    velocity_magnitude(physics_mut(list, object, p))
}

/// `calcSlowDownDist`: the distance to brake from one speed to another,
/// with a 5% fudge.
fn calc_slow_down_dist(cur_speed: f32, desired_speed: f32, max_braking: f32) -> f32 {
    let delta = cur_speed - desired_speed;
    if delta <= 0.0 {
        return 0.0;
    }
    let dist = (delta * delta / max_braking.abs()) * 0.5;
    dist * 1.05
}

/// x87 `FPATAN`: the correctly rounded 64-bit-significand result, then one
/// rounding to `Real`.
pub(super) fn atan2(y: f32, x: f32) -> f32 {
    iron_dunes_core::fast_math::x87_atan2(y, x)
}

/// The extended `FPATAN` value rounded to `f64`, for callers that compare
/// against the oracle's raw bits.  The true x87 value carries 64
/// significand bits; this `f64` keeps 53 and is only a diagnostic view.
pub fn atan2_raw(y: f32, x: f32) -> f64 {
    let value = iron_dunes_core::fast_math::x87_atan2_dd(y, x);
    value.hi + value.lo
}

/// `atan2(y, x) - angle` rounded once to `Real` for the ordinary case, as
/// x87's single `fsub` does; computing the difference in `f64` and then
/// casting can round twice. At an exact f32 midpoint the residual of the
/// x87 `fpatan` result decides (the oracle's frame-480 amount `30268B23`
/// is one below the tie-to-even `30268B24`), which the f64 value cannot
/// supply.
pub fn atan2_diff(y: f32, x: f32, angle: f32) -> f32 {
    iron_dunes_core::fast_math::x87_atan2_diff(y, x, angle)
}

/// The object's physics, which a locomotor needs.
fn physics(list: &ObjectList, object: usize, p: usize) -> &Physics {
    match &list.objects[object].modules[p].state {
        ModuleState::Physics(physics) => physics,
        _ => unreachable!("a physics module"),
    }
}

fn physics_mut(list: &mut ObjectList, object: usize, p: usize) -> &mut Physics {
    match &mut list.objects[object].modules[p].state {
        ModuleState::Physics(physics) => physics,
        _ => unreachable!("a physics module"),
    }
}

/// `PhysicsBehavior::getVelocityMagnitude`, caching it.
pub(crate) fn velocity_magnitude(physics: &mut Physics) -> f32 {
    if physics.vel_mag == crate::physics::INVALID_VEL_MAG {
        let [x, y, z] = physics.vel;
        physics.vel_mag = crate::physics::vel_magnitude_of([x, y, z]);
    }
    physics.vel_mag
}

/// `PhysicsBehavior::getForwardSpeed2D`: the velocity scaled, axis by
/// axis, by the facing, negative when it points backward.
///
/// The compiled body (0x5a5c20 in the rng build) stores `vx` and `vy` to
/// `Real`, but squares `vy` from the register it was just stored from,
/// and the squares, the sum and `FSQRT` stay on the x87 stack: see
/// [`x87_forward_speed`].
fn forward_speed_2d(list: &ObjectList, object: usize, physics: &Physics) -> f32 {
    let dir = unit_direction_2d(&list.objects[object]);
    let vx = physics.vel[0] * dir[0];
    let vy = physics.vel[1] * dir[1];
    let speed = x87_forward_speed([physics.vel[1], dir[1]], &[vx]);
    if vx + vy >= 0.0 {
        speed
    } else {
        -speed
    }
}

/// The speed `getForwardSpeed2D`/`3D` compute on the x87 stack. The last
/// component, `last[0] * last[1]`, is stored to `Real` with `FST` and then
/// squared as the register (rounded to 24 bits, extended exponent) times
/// the stored copy; the others' stored values are squared and added in
/// order; precision control rounds each step to 24 bits and only the
/// caller's store rounds to `f32`. In `f32` the square of a component
/// below about 1e-19 underflows, so a vehicle whose velocity is crosswise
/// to a facing a few subnormals off an axis would read no speed where
/// retail reads a few subnormals (and turns by about one).
pub(crate) fn x87_forward_speed(last: [f32; 2], stored: &[f32]) -> f32 {
    use crate::physics::x87_round_to_reg24;
    use iron_dunes_core::fast_math::X87Dd;
    let reg = x87_round_to_reg24(f64::from(last[0]) * f64::from(last[1]), 0.0);
    let mut sum = x87_round_to_reg24(reg * f64::from(reg as f32), 0.0);
    for &v in stored {
        let square = x87_round_to_reg24(f64::from(v) * f64::from(v), 0.0);
        let total = X87Dd::from_f64(sum).add(X87Dd::from_f64(square));
        sum = x87_round_to_reg24(total.hi, total.lo);
    }
    x87_round_to_reg24(sum.sqrt(), 0.0) as f32
}

/// [`forward_speed_2d`] of an object's physics module.
pub(super) fn forward_speed_of(list: &ObjectList, object: usize, p: usize) -> f32 {
    forward_speed_2d(list, object, physics(list, object, p))
}

/// `AIUpdateInterface::getCurLocomotorSpeed`.
pub(super) fn current_locomotor_speed(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> f32 {
    let state = super::ai(list, object, module);
    state.current_locomotor.map_or(0.0, |current| {
        let damage = damage_state(list, object);
        max_speed(ctx, &state.locomotor_set.locomotors[current], damage)
    })
}

/// `obj->getAIUpdateInterface()->getCurLocomotorSpeed()` for the client
/// (`W3DTankDraw::doDrawModule`): `None` without an AI update.
pub fn current_locomotor_speed_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<f32> {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))?;
    Some(current_locomotor_speed(list, ctx, object, module))
}

/// `PhysicsBehavior::scrubVelocity2D`: the speed across the ground cut
/// to the desired one, or stopped below a thousandth.
pub(crate) fn scrub_velocity_2d(physics: &mut Physics, desired: f32) {
    if desired < 0.001 {
        physics.vel[0] = 0.0;
        physics.vel[1] = 0.0;
    } else {
        let cur = (physics.vel[0] * physics.vel[0] + physics.vel[1] * physics.vel[1]).sqrt();
        if desired > cur {
            return;
        }
        let scale = desired / cur;
        physics.vel[0] *= scale;
        physics.vel[1] *= scale;
    }
    physics.vel_mag = crate::physics::INVALID_VEL_MAG;
}

/// The surfaces of the object's current locomotor, if it has one.
pub(crate) fn current_locomotor_surfaces(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Option<u32> {
    let state = super::ai(list, object, module);
    state
        .current_locomotor
        .map(|current| template(ctx, &state.locomotor_set.locomotors[current]).surfaces)
}

/// `Locomotor::getMovePriority` of the current locomotor.
pub(crate) fn current_locomotor_priority(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Option<usize> {
    let state = super::ai(list, object, module);
    state
        .current_locomotor
        .map(|current| template(ctx, &state.locomotor_set.locomotors[current]).move_priority)
}

/// `Pathfinder::validMovementTerrain` on the ground layer: a cell on the
/// map that is an obstacle or impassable, or whose type the locomotor's
/// own surfaces cross. The garrison and transport callers pass
/// `LAYER_GROUND`, as `reference/ea-GarrisonContain.cpp:1518-1526` does;
/// a moving unit's own checks use [`valid_movement_terrain_on_layer`]
/// with its current layer.
pub(crate) fn valid_movement_terrain(list: &ObjectList, surfaces: u32, pos: [f32; 3]) -> bool {
    valid_movement_terrain_on_layer(list, LAYER_GROUND, surfaces, pos)
}

/// `Pathfinder::validMovementTerrain` on a layer: the cell the layer
/// holds there (or the ground's where it holds none), off the map when
/// there is none. An obstacle or impassable cell is always valid; else
/// the locomotor's surfaces must cross the cell's type.
pub(crate) fn valid_movement_terrain_on_layer(
    list: &ObjectList,
    layer: u8,
    surfaces: u32,
    pos: [f32; 3],
) -> bool {
    let x = real_to_int_floor(pos[0] * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
    let y = real_to_int_floor(pos[1] * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
    let Some(cell) = list.pathfinder.cell_on(layer, x, y) else {
        return false;
    };
    use crate::pathfind::CellType;
    if matches!(cell.kind, CellType::Obstacle | CellType::Impassable) {
        return true;
    }
    surfaces & valid_surfaces_for_cell_type(cell.kind) != 0
}

/// `Locomotor::fixInvalidPosition`: a unit (not a dozer) standing where
/// it cannot is pushed away from the invalid cells around it, unless it
/// is already leaving; its speed toward them is first taken away.
fn fix_invalid_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    p: usize,
) -> bool {
    if is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "DOZER",
    ) {
        return false;
    }
    let (mut dx, mut dy) = (0, 0);
    for j in -1i32..2 {
        for i in -1i32..2 {
            let mut pos = list.objects[object].position;
            pos[0] += i as f32 * PATHFIND_CELL_SIZE_F;
            pos[1] += j as f32 * PATHFIND_CELL_SIZE_F;
            if !valid_movement_terrain_on_layer(list, list.objects[object].layer, surfaces, pos) {
                dx -= i.signum();
                dy -= j.signum();
            }
        }
    }
    if dx == 0 && dy == 0 {
        return false;
    }
    let mass = crate::physics::get_mass(list, ctx, object);
    let vel = physics(list, object, p).vel;
    let Some((push, correction)) = invalid_position_forces(dx, dy, mass, vel) else {
        return false;
    };
    if let Some(push) = push {
        apply_motive_force(list, ctx, object, p, push);
    }
    apply_motive_force(list, ctx, object, p, correction);
    true
}

/// `fixInvalidPosition`'s forces for a push of `dx`, `dy` cells: none when
/// already moving out at more than a quarter; else first, when moving
/// in, a push out by the root of that speed, then the correction. As the
/// rng build compiles it (`0x6051de`-`0x6052f7`): the correction is
/// `getMass() * dx` times `0.2` (the folded `/ 5`), the inlined
/// `Coord3D::normalize` divides each component by the length, the dot
/// adds the y product first, and each push component is
/// `getMass() * normalized * root`. An unordered dot takes both branches
/// as a smaller one would (`test ah,0x41` / `test ah,0x1`).
fn invalid_position_forces(
    dx: i32,
    dy: i32,
    mass: f32,
    vel: [f32; 3],
) -> Option<(Option<[f32; 3]>, [f32; 3])> {
    let correction = [mass * dx as f32 * 0.2, mass * dy as f32 * 0.2, 0.0];
    let len = (correction[1] * correction[1] + correction[0] * correction[0]).sqrt();
    let mut normalized = correction;
    if len != 0.0 {
        normalized = [correction[0] / len, correction[1] / len, 0.0];
    }
    let dot = normalized[1] * vel[1] + normalized[0] * vel[0];
    if dot > 0.25 {
        return None;
    }
    let mut push = None;
    if dot < 0.0 || dot.is_nan() {
        let root = (-dot).sqrt();
        push = Some([
            mass * normalized[0] * root,
            mass * normalized[1] * root,
            0.0,
        ]);
    }
    Some((push, correction))
}

/// One `pivot` CRCDEBUG matrix line (`-LogObjectCRCs` oracle): the 12
/// `Real` words row by row, ` | ` between rows.
fn pivot_matrix_line(label: &str, m: &Matrix3D) -> String {
    let rows: Vec<String> =
        m.0.iter()
            .map(|row| {
                row.iter()
                    .map(|value| format!("{:08X}", value.to_bits()))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
    format!("pivot {label} {}", rows.join(" | "))
}

/// `Locomotor::rotateObjAroundLocoPivot` without a pivot offset (or
/// braking): the object turns toward the goal by at most the turn rate;
/// the angle it had to turn comes back with the turn. A pivot offset turns it around a point ahead of it, which is not
/// ported.
fn rotate_obj_around_loco_pivot(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    locomotor: &Locomotor,
    goal: [f32; 3],
    max_turn_rate: f32,
) -> io::Result<(i8, f32)> {
    let mut offset = template(ctx, locomotor).turn_pivot_offset;
    if locomotor.flags & IS_BRAKING != 0 {
        offset = 0.0;
    }
    let o = &list.objects[object];
    if offset != 0.0 {
        let radius = bounding_circle_radius(&o.geometry);
        let turn_point_offset = offset * radius;
        let dir = unit_direction_2d(o);
        let turn_pos = [
            o.position[0] + dir[0] * turn_point_offset,
            o.position[1] + dir[1] * turn_point_offset,
        ];
        let (dx, dy) = (goal[0] - turn_pos[0], goal[1] - turn_pos[1]);
        // The original leaves the relative angle unset here, which treads
        // read uninitialized; none is taken.
        if dx.abs() < 0.1 && dy.abs() < 0.1 {
            return Ok((TURN_NONE, 0.0));
        }
        // `Real desiredAngle = atan2(dy, dx);` stores the 64-bit `FPATAN`
        // result to `Real`; the inlined `stdAngleDiff` then subtracts the
        // `Real` orientation from that unrounded value and rounds the
        // difference once to `Real` (x87 precision control is 24 bits:
        // reference/ea-GameLogic.cpp:215-217). The oracle's frame-90
        // amount 3C508469 is this single-rounded difference.
        let desired = atan2(dy, dx);
        let mut amount = normalize_angle(atan2_diff(dy, dx, o.orientation))?;
        let rel_angle = amount;
        let turn = if amount > max_turn_rate {
            amount = max_turn_rate;
            TURN_POSITIVE
        } else if amount < -max_turn_rate {
            amount = -max_turn_rate;
            TURN_NEGATIVE
        } else {
            TURN_NONE
        };
        let mut tmp = Matrix3D::IDENTITY;
        tmp.translate([turn_pos[0], turn_pos[1], 0.0]);
        tmp.pre_rotate_z(amount);
        tmp.translate([-turn_pos[0], -turn_pos[1], 0.0]);
        let r = o
            .rotation
            .unwrap_or_else(|| crate::art::orientation_rotation(o.orientation));
        let p = o.position;
        let transform = Matrix3D([
            [r[0][0], r[0][1], r[0][2], p[0]],
            [r[1][0], r[1][1], r[1][2], p[1]],
            [r[2][0], r[2][1], r[2][2], p[2]],
        ]);
        let m = Matrix3D::multiply_retail_x87(&tmp, &transform);
        crate::logic_crc::with_crc_debug(|debug| {
            if let Some(debug) = debug {
                debug.log(format!(
                    "pivot obj {} angle {:08X} dir {:08X} {:08X} radius {:08X} tpo {:08X} turnPos {:08X} {:08X} dxdy {:08X} {:08X} desired {:08X} amount {:08X}",
                    o.id,
                    o.orientation.to_bits(),
                    dir[0].to_bits(),
                    dir[1].to_bits(),
                    radius.to_bits(),
                    turn_point_offset.to_bits(),
                    turn_pos[0].to_bits(),
                    turn_pos[1].to_bits(),
                    dx.to_bits(),
                    dy.to_bits(),
                    desired.to_bits(),
                    amount.to_bits(),
                ));
                debug.log(pivot_matrix_line("tmp", &tmp));
                debug.log(pivot_matrix_line("in", &transform));
                debug.log(pivot_matrix_line("out", &m));
            }
        });
        set_transform_matrix(list, ctx, object, &m)?;
        crate::logic_crc::with_crc_debug(|debug| {
            if let Some(debug) = debug {
                debug.log(format!(
                    "pivot after orientation {:08X}",
                    list.objects[object].orientation.to_bits()
                ));
            }
        });
        return Ok((turn, rel_angle));
    }
    let angle = o.orientation;
    // The non-pivot branch has the same codegen: the extended `FPATAN`
    // value is stored once to `Real`, and the inline `stdAngleDiff` rounds
    // the difference once (the oracle's frame-100 object-198 amount is
    // B820B380, not the two-step B8208000).
    let dy = goal[1] - o.position[1];
    let dx = goal[0] - o.position[0];
    let desired = atan2(dy, dx);
    let mut amount = normalize_angle(atan2_diff(dy, dx, angle))?;
    let rel_angle = amount;
    let turn = if amount > max_turn_rate {
        amount = max_turn_rate;
        TURN_POSITIVE
    } else if amount < -max_turn_rate {
        amount = -max_turn_rate;
        TURN_NEGATIVE
    } else {
        TURN_NONE
    };
    set_orientation(list, ctx, object, normalize_angle(angle + amount)?)?;
    crate::logic_crc::with_crc_debug(|debug| {
        if let Some(debug) = debug {
            debug.log(format!(
                "rotate obj {} angle {:08X} goal {:08X} {:08X} desired {:08X} amount {:08X} after {:08X}",
                list.objects[object].id,
                angle.to_bits(),
                goal[0].to_bits(),
                goal[1].to_bits(),
                desired.to_bits(),
                amount.to_bits(),
                list.objects[object].orientation.to_bits(),
            ));
        }
    });
    Ok((turn, rel_angle))
}

/// The point `locoUpdate_moveTowardsAngle` asks the object to face:
/// `pos + (Cos(angle), Sin(angle)) * 1000`. `Cos`/`Sin` return their
/// extended x87 result before it is stored to `Real`; the multiply rounds
/// to `Real`, then the add rounds again (precision control 24). The
/// oracle's logged `cos`/`sin` are the stored `Real` values, so using
/// them here reproduces neither the desired point nor the transform.
pub fn towards_angle_desired(goal_angle: f32, pos: [f32; 2]) -> [f32; 2] {
    use iron_dunes_core::fast_math::{x87_round_to_f32, X87Dd};
    let (sin, cos) = iron_dunes_core::fast_math::x87_sin_cos_dd(goal_angle);
    let scaled = |value: X87Dd| {
        let product = value.round_to_x87().mul(X87Dd::from_f64(1000.0));
        x87_round_to_f32(product.hi, product.lo)
    };
    [pos[0] + scaled(cos), pos[1] + scaled(sin)]
}

/// `Locomotor::locoUpdate_moveTowardsAngle`: with no physics, nothing. With
/// a least speed, the object moves at it in that direction. With none, it
/// turns toward a point far off at the angle, and physics notes the turn;
/// then the height behavior.
pub(super) fn move_towards_angle(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    goal_angle: f32,
) -> io::Result<()> {
    let Some(p) = physics_module(list, ctx, object) else {
        return Ok(());
    };
    let locomotor = &mut ai_mut(list, object, module).locomotor_set.locomotors[current];
    locomotor.flags &= !MAINTAIN_POS_IS_VALID;
    let locomotor = locomotor.clone();
    if physics(list, object, p).flags & IS_STUNNED != 0 {
        return Ok(());
    }
    let min_speed = template(ctx, &locomotor).min_speed;
    if min_speed > 0.0 {
        let pos = list.objects[object].position;
        let (sin, cos) = crate::art::sin_cos_x87(goal_angle);
        // One x87 multiply-add per axis, rounded once on the store.
        let desired = [
            (f64::from(pos[0]) + f64::from(cos) * f64::from(min_speed) * 2.0) as f32,
            (f64::from(pos[1]) + f64::from(sin) * f64::from(min_speed) * 2.0) as f32,
            pos[2],
        ];
        let mut blocked = false;
        return move_towards_position(
            list,
            ctx,
            object,
            module,
            current,
            desired,
            99999.0,
            min_speed,
            &mut blocked,
        );
    }
    let pos = list.objects[object].position;
    let (sin, cos) = crate::art::sin_cos_x87(goal_angle);
    let point = towards_angle_desired(goal_angle, [pos[0], pos[1]]);
    let desired = [point[0], point[1], pos[2]];
    crate::logic_crc::with_crc_debug(|debug| {
        if let Some(debug) = debug {
            debug.log(format!(
                "towardsAngle obj {} goal {:08X} cos {:08X} sin {:08X} pos {:08X} {:08X} desired {:08X} {:08X}",
                list.objects[object].id,
                goal_angle.to_bits(),
                cos.to_bits(),
                sin.to_bits(),
                pos[0].to_bits(),
                pos[1].to_bits(),
                desired[0].to_bits(),
                desired[1].to_bits(),
            ));
        }
    });
    let turn_rate = max_turn_rate(ctx, &locomotor, damage_state(list, object));
    let (rotating, _) =
        rotate_obj_around_loco_pivot(list, ctx, object, &locomotor, desired, turn_rate)?;
    physics_mut(list, object, p).turning = rotating;
    let pos = list.objects[object].position;
    handle_behavior_z(list, ctx, object, module, current, p, pos)?;
    Ok(())
}

/// `Locomotor::locoUpdate_moveTowardsPosition`: the locomotor stops
/// holding its position and goes no faster than its top speed; far
/// enough from the goal to stop from top speed, it stops braking. A
/// stunned object does nothing, and a ground unit off the terrain it
/// can cross is pushed back toward it. A goal farther in a straight
/// line than along the path counts from there (twice as far brakes).
/// Every unit takes a null motive force, which marks it as driven; one
/// still blocked (no slower than it wants to go, and not flying) slows
/// and only turns toward the goal (unless it wanders), then minds its
/// height. Otherwise, on the ground or allowed motive force in the air,
/// the locomotor moves it, then minds its height, and the object's
/// braking status follows the locomotor's; an object that was braking
/// slides straight toward the goal at its forward speed (at least a
/// third of a cell a second), not past it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn move_towards_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    goal: [f32; 3],
    mut on_path_dist_to_goal: f32,
    mut desired_speed: f32,
    blocked: &mut bool,
) -> io::Result<()> {
    let damage = damage_state(list, object);
    let locomotor = &mut ai_mut(list, object, module).locomotor_set.locomotors[current];
    locomotor.flags &= !MAINTAIN_POS_IS_VALID;
    let max = max_speed(ctx, locomotor, damage);
    if desired_speed > max {
        desired_speed = max;
    }
    let brake = braking(ctx, locomotor);
    let dist_to_stop_at_max_speed = (max / brake) * max / 2.0;
    if on_path_dist_to_goal > PATHFIND_CELL_SIZE_F
        && on_path_dist_to_goal > dist_to_stop_at_max_speed
    {
        locomotor.flags &= !IS_BRAKING;
        locomotor.braking_factor = 1.0;
    }
    let Some(p) = physics_module(list, ctx, object) else {
        return Ok(());
    };
    if physics(list, object, p).flags & IS_STUNNED != 0 {
        return Ok(());
    }
    let locomotor = ai(list, object, module).locomotor_set.locomotors[current].clone();
    let loco = template(ctx, &locomotor);
    let air = surface("AIR");
    let pos = list.objects[object].position;
    if loco.surfaces & air == 0
        && !valid_movement_terrain_on_layer(list, list.objects[object].layer, loco.surfaces, pos)
        && locomotor.flags & ALLOW_INVALID_POSITION == 0
        && fix_invalid_position(list, ctx, object, loco.surfaces, p)
    {
        return Ok(());
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    // `dz` too is taken here, before the move: projectiles brake with it.
    let (dx, dy, dz) = (goal[0] - pos[0], goal[1] - pos[1], goal[2] - pos[2]);
    let dist = (dx * dx + dy * dy).sqrt();
    if dist > on_path_dist_to_goal {
        if !is_kind_of(thing, "PROJECTILE") && dist > 2.0 * on_path_dist_to_goal {
            ai_mut(list, object, module).locomotor_set.locomotors[current].flags |= IS_BRAKING;
        }
        on_path_dist_to_goal = dist;
    }
    let mut height_above_surface = pos[2]
        - crate::ai::clipped_layer_height(
            &list.bridges,
            &list.pathfinder,
            ctx,
            pos[0],
            pos[1],
            list.objects[object].layer,
        )?;
    if list.objects[object].status & OBJECT_STATUS_DECK_HEIGHT_OFFSET != 0 {
        height_above_surface -= crate::physics::carrier_deck_height(list, ctx, object);
    }
    let treat_as_airborne = height_above_surface > -(3.0 * 3.0) * ctx.minefield.gravity;
    apply_motive_force(list, ctx, object, p, [0.0; 3]);
    if *blocked {
        if desired_speed > velocity_magnitude(physics_mut(list, object, p)) {
            *blocked = false;
        }
        if treat_as_airborne && loco.surfaces & air != 0 {
            *blocked = false;
        }
    }
    if *blocked {
        // `rotateObjAroundLocoPivot` reads the locomotor's flags as they
        // stand now: a goal farther than twice the on-path distance has
        // just set `IS_BRAKING` above, and a braking locomotor turns in
        // place rather than around its pivot.
        let locomotor = ai(list, object, module).locomotor_set.locomotors[current].clone();
        scrub_velocity_2d(physics_mut(list, object, p), desired_speed);
        let turn_rate = max_turn_rate(ctx, &locomotor, damage);
        if loco.wander_width_factor == 0.0 {
            *blocked =
                rotate_obj_around_loco_pivot(list, ctx, object, &locomotor, goal, turn_rate)?.0
                    != TURN_NONE;
        }
        handle_behavior_z(list, ctx, object, module, current, p, goal)?;
        return Ok(());
    }
    let appearance = APPEARANCE_NAMES[loco.appearance];
    if appearance == "WINGS" {
        ai_mut(list, object, module).locomotor_set.locomotors[current].flags &= !IS_BRAKING;
    }
    let was_braking = list.objects[object].status & OBJECT_STATUS_BRAKING != 0;
    physics_mut(list, object, p).turning = TURN_NONE;
    if loco.allow_motive_force_while_airborne || !treat_as_airborne {
        match appearance {
            "TREADS" => move_towards_position_treads(
                list,
                ctx,
                object,
                module,
                current,
                p,
                goal,
                on_path_dist_to_goal,
                desired_speed,
            )?,
            "TWO_LEGS" => move_towards_position_legs(
                list,
                ctx,
                object,
                module,
                current,
                p,
                goal,
                on_path_dist_to_goal,
                desired_speed,
            )?,
            "CLIMBER" => move_towards_position_climb(
                list,
                ctx,
                object,
                module,
                current,
                p,
                goal,
                on_path_dist_to_goal,
                desired_speed,
            )?,
            "FOUR_WHEELS" | "MOTORCYCLE" => move_towards_position_wheels(
                list,
                ctx,
                object,
                module,
                current,
                p,
                goal,
                on_path_dist_to_goal,
                desired_speed,
            )?,
            "THRUST" => move_towards_position_thrust(
                list,
                ctx,
                object,
                module,
                current,
                p,
                goal,
                on_path_dist_to_goal,
                desired_speed,
            )?,
            "HOVER" => move_towards_position_hover(
                list,
                ctx,
                object,
                module,
                current,
                p,
                goal,
                on_path_dist_to_goal,
                desired_speed,
            )?,
            // Wings have no more than the 2D part.
            "WINGS" => move_towards_position_other(
                list,
                ctx,
                object,
                module,
                current,
                p,
                goal,
                on_path_dist_to_goal,
                desired_speed,
            )?,
            // `case LOCO_OTHER: default:` in `Locomotor.cpp`: every other
            // appearance, including one this port has not named, uses the
            // same behaviour. `APPEARANCE_NAMES` has exactly nine entries
            // today, so only `"OTHER"` reaches this arm.
            _ => move_towards_position_other(
                list,
                ctx,
                object,
                module,
                current,
                p,
                goal,
                on_path_dist_to_goal,
                desired_speed,
            )?,
        }
    }
    handle_behavior_z(list, ctx, object, module, current, p, goal)?;
    let braking_now =
        ai(list, object, module).locomotor_set.locomotors[current].flags & IS_BRAKING != 0;
    let o = &mut list.objects[object];
    if braking_now {
        o.status |= OBJECT_STATUS_BRAKING;
    } else {
        o.status &= !OBJECT_STATUS_BRAKING;
    }
    if was_braking {
        let mut pos = list.objects[object].position;
        if is_kind_of(thing, "PROJECTILE") {
            // Projectiles never stop braking once they start, and cheat in
            // three dimensions.
            list.objects[object].status |= OBJECT_STATUS_BRAKING;
            // The compiled sum adds dz² to the stored dx² before dy²
            // (`0x60590b-0x60591d`): `(dz² + dx²) + dy²`.
            let dist = (dz * dz + dx * dx + dy * dy).sqrt();
            let mut vel = velocity_magnitude(physics_mut(list, object, p));
            let min_vel = PATHFIND_CELL_SIZE_F / LOGICFRAMES_PER_SECOND;
            if vel < min_vel {
                vel = min_vel;
            }
            if vel > dist {
                vel = dist;
            }
            if dist > 0.001 {
                let inv = 1.0 / dist;
                pos[0] += dx * inv * vel;
                pos[1] += dy * inv * vel;
                pos[2] += dz * inv * vel;
            }
        } else if dist > 0.001 {
            let mut vel = forward_speed_2d(list, object, physics(list, object, p)).abs();
            let min_vel = PATHFIND_CELL_SIZE_F / LOGICFRAMES_PER_SECOND;
            if vel < min_vel {
                vel = min_vel;
            }
            if vel > dist {
                vel = dist;
            }
            let inv = 1.0 / dist;
            pos[0] += dx * inv * vel;
            pos[1] += dy * inv * vel;
        }
        set_position(list, ctx, object, pos)?;
    }
    Ok(())
}

/// `tryToRotateVector3D`: the angle turned, and the direction turning from
/// one direction toward another by no more than the angle gives.
fn try_to_rotate_vector_3d(max_angle: f32, cur: [f32; 3], goal: [f32; 3]) -> (f32, [f32; 3]) {
    if max_angle.abs() < TINY_EPSILON {
        return (0.0, cur);
    }
    let cur_dir = normalize(cur);
    let goal_dir = normalize(goal);
    // `Vector3::Dot_Product` adds the z and y products before x
    // (`0x607d2a-0x607d3e`).
    let cosine = (cur_dir[2] * goal_dir[2] + cur_dir[1] * goal_dir[1]) + cur_dir[0] * goal_dir[0];
    let between = iron_dunes_core::fast_math::x87_acos(cosine.clamp(-1.0, 1.0));
    if between.abs() <= max_angle {
        return (between, goal_dir);
    }
    // Around the axis perpendicular to the two, by Matrix3D::Set.
    let [x, y, z] = normalize([
        cur_dir[1] * goal_dir[2] - cur_dir[2] * goal_dir[1],
        cur_dir[2] * goal_dir[0] - cur_dir[0] * goal_dir[2],
        cur_dir[0] * goal_dir[1] - cur_dir[1] * goal_dir[0],
    ]);
    // `0x607eb9`: `FSIN` and `FCOS` leave 64-bit significands on the x87
    // stack, while the unit's 24-bit precision control rounds each
    // arithmetic result to `Real`.  `1 - cos` is one rounded subtraction,
    // but every product with sine or cosine uses the unrounded
    // trigonometric result before it is rounded to `Real`.
    let (sin, cos) = iron_dunes_core::fast_math::x87_sin_cos_dd(max_angle);
    let sin = sin.round_to_x87();
    let cos = cos.round_to_x87();
    let one_minus_cos = iron_dunes_core::fast_math::X87Dd::ONE.sub(cos);
    let d = iron_dunes_core::fast_math::x87_round_to_f32(one_minus_cos.hi, one_minus_cos.lo);
    let xy = d * y * x;
    let zs = mul_x87_f32(z, sin);
    let zx = d * z * x;
    let ys = mul_x87_f32(y, sin);
    let yz = d * z * y;
    let xs = mul_x87_f32(x, sin);
    let rows = [
        [x * x + mul_x87_f32(1.0 - x * x, cos), xy - zs, zx + ys],
        [xy + zs, y * y + mul_x87_f32(1.0 - y * y, cos), yz - xs],
        [zx - ys, yz + xs, z * z + mul_x87_f32(1.0 - z * z, cos)],
    ];
    // `Matrix3D::Rotate_Vector` (0x8b7150) adds the z and x products
    // before the y product for rows 1 and 2, `(R12*vz + R10*vx) + R11*vy`,
    // but the z and y products before the x product for row 0,
    // `(R02*vz + R01*vy) + R00*vx`. The rows 1-2 association is visible in
    // 05-01-50's missile 517 transform at frame 3399, the row 0 one in
    // Kana's missile 413 at frame 3517.
    let [r0, r1, r2] = rows;
    let actual = [
        (r0[2] * cur_dir[2] + r0[1] * cur_dir[1]) + r0[0] * cur_dir[0],
        (r1[2] * cur_dir[2] + r1[0] * cur_dir[0]) + r1[1] * cur_dir[1],
        (r2[2] * cur_dir[2] + r2[0] * cur_dir[0]) + r2[1] * cur_dir[1],
    ];
    (max_angle, actual)
}

/// `calcDirectionToApplyThrust`: the direction to push in so that the
/// velocity (with a frame's gravity) points at the goal soonest, or, with
/// no useful solution, the direction to the goal.
fn calc_direction_to_apply_thrust(
    forward: [f32; 3],
    pos: [f32; 3],
    goal: [f32; 3],
    vel: [f32; 3],
    gravity: f32,
    max_accel: f32,
) -> [f32; 3] {
    let to_goal = [0, 1, 2].map(|i| goal[i] - pos[i]);
    let length2 = |v: [f32; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let dist_sqr = length2(to_goal);
    if dist_sqr.abs() < TINY_EPSILON {
        return forward;
    }
    let cur_vel = [vel[0], vel[1], vel[2] + gravity];
    let dist = dist_sqr.sqrt();
    let vel_mag_sqr = length2(cur_vel);
    let vel_mag = vel_mag_sqr.sqrt();
    let denom = vel_mag_sqr - max_accel * max_accel;
    if denom.abs() >= TINY_EPSILON {
        // Solve the (greatly simplified) quadratic.
        let mut t = (dist * (vel_mag + max_accel)) / denom;
        let t2 = (dist * (vel_mag - max_accel)) / denom;
        if t >= 0.0 || t2 >= 0.0 {
            // The smallest positive one.
            if t < 0.0 || (t2 >= 0.0 && t2 < t) {
                t = t2;
            }
            if t.abs() >= TINY_EPSILON {
                return normalize_out_of_line([0, 1, 2].map(|i| to_goal[i] / t - cur_vel[i]));
            }
        }
    }
    // Both results go through the out-of-line `Vector3::Normalize`
    // (`call 0x42eaa0` at 0x6078d6), not an inlined copy.
    normalize_out_of_line(to_goal)
}

/// `Locomotor::moveTowardsPositionThrust`: a missile keeps its speed
/// (the least once within braking distance of the goal), holds its
/// preferred height (unless told to be precise), pushes as near the
/// direction that reaches the goal as its thrust angle lets it, and turns
/// along its velocity, or to the goal, three times as fast, when braking.
#[allow(clippy::too_many_arguments)]
fn move_towards_position_thrust(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
    goal: [f32; 3],
    on_path_dist_to_goal: f32,
    desired_speed: f32,
) -> io::Result<()> {
    let damage = damage_state(list, object);
    let locomotor = ai(list, object, module).locomotor_set.locomotors[current].clone();
    let loco = template(ctx, &locomotor);
    let mut max_forward = max_speed(ctx, &locomotor, damage);
    let min_speed = loco.min_speed;
    let mut desired_speed = if desired_speed < min_speed {
        min_speed
    } else if desired_speed > max_forward {
        max_forward
    } else {
        desired_speed
    };
    let forward = crate::physics::x_vector(&list.objects[object]);
    let vel = physics(list, object, p).vel;
    let (vx, vy, vz) = (
        vel[0] * forward[0],
        vel[1] * forward[1],
        vel[2] * forward[2],
    );
    let actual_forward = {
        // `getForwardSpeed3D` (0x5a6792-0x5a67b8) sums z, y, then x, for
        // both the speed and the dot.
        // `vz` is squared from its register, as `getForwardSpeed2D`
        // squares `vy` ([`x87_forward_speed`]).
        let speed = x87_forward_speed([vel[2], forward[2]], &[vy, vx]);
        if vz + vy + vx >= 0.0 {
            speed
        } else {
            -speed
        }
    };
    let brake = braking(ctx, &locomotor);
    if brake > 0.0 {
        let slow_down = calc_slow_down_dist(actual_forward, min_speed, brake);
        if on_path_dist_to_goal < slow_down
            && locomotor.flags & NO_SLOW_DOWN_AS_APPROACHING_DEST == 0
        {
            desired_speed = min_speed;
        }
    }
    let pos = list.objects[object].position;
    let mut local_goal = goal;
    if locomotor.preferred_height != 0.0 && locomotor.flags & PRECISE_Z_POS == 0 {
        let surface = match ctx.terrain {
            Some(terrain) => terrain.surface_height(pos[0], pos[1])?,
            None => 0.0,
        };
        local_goal[2] = locomotor.preferred_height + surface;
        let delta = (local_goal[2] - pos[2]) * locomotor.preferred_height_damping;
        local_goal[2] = pos[2] + delta;
    }
    let speed_delta = desired_speed - actual_forward;
    let max_accel = if speed_delta > 0.0 || brake == 0.0 {
        max_acceleration(ctx, &locomotor, damage)
    } else {
        -brake
    };
    let mut turn_rate = max_turn_rate(ctx, &locomotor, damage);
    let gravity = ctx.minefield.gravity;
    let desired_thrust =
        calc_direction_to_apply_thrust(forward, pos, local_goal, vel, gravity, max_accel);
    let max_thrust_angle = if turn_rate > 0.0 {
        loco.max_thrust_angle
    } else {
        0.0
    };
    let (thrust_angle, thrust_dir) =
        try_to_rotate_vector_3d(max_thrust_angle, forward, desired_thrust);
    // It orients along its velocity, not the direction of its thrust.
    if velocity_magnitude(physics_mut(list, object, p)).abs() >= TINY_EPSILON {
        let mut direction = vel;
        let mut adjust = true;
        if list.objects[object].status & OBJECT_STATUS_BRAKING != 0 {
            // It aligns to the target, as that is where it is going anyway.
            direction = [0, 1, 2].map(|i| goal[i] - pos[i]);
            // Summed z² + y² + x² (0x6079a6-0x6079c7).
            let length2 = direction[2] * direction[2]
                + direction[1] * direction[1]
                + direction[0] * direction[0];
            if length2.abs() < TINY_EPSILON {
                adjust = false;
            }
            turn_rate *= 3.0;
        }
        if adjust {
            let (angle, actual) = try_to_rotate_vector_3d(turn_rate, forward, direction);
            if angle != 0.0 {
                let m = build_transform_matrix(pos, actual);
                set_transform_matrix(list, ctx, object, &m)?;
            }
        }
    }
    if speed_delta != 0.0 || thrust_angle != 0.0 {
        if max_forward <= 0.0 {
            max_forward = 0.01;
        }
        let damping = (max_accel / max_forward).clamp(0.0, 1.0);
        let vel = physics(list, object, p).vel;
        let mass = crate::physics::get_mass(list, ctx, object);
        let force = [0, 1, 2].map(|i| mass * (thrust_dir[i] * max_accel - vel[i] * damping));
        apply_motive_force(list, ctx, object, p, force);
    }
    Ok(())
}

/// `Locomotor::maintainCurrentPositionThrust`.
pub(super) fn maintain_current_position_thrust(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
) -> io::Result<()> {
    let locomotor = &ai(list, object, module).locomotor_set.locomotors[current];
    let (goal, min_speed) = (locomotor.maintain_pos, template(ctx, locomotor).min_speed);
    move_towards_position_thrust(list, ctx, object, module, current, p, goal, 0.0, min_speed)
}

/// `Locomotor::moveTowardsPositionLegs`: infantry (not downhill-only
/// units below their goal) turn toward the goal, wandering from side to
/// side if they wander, and keep a speed that drops the more they have to
/// turn (none past 45 degrees), down to the least speed once within
/// braking distance of the goal, accelerating or braking along their
/// new facing with no more force than they need.
#[allow(clippy::too_many_arguments)]
fn move_towards_position_legs(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
    goal: [f32; 3],
    on_path_dist_to_goal: f32,
    mut desired_speed: f32,
) -> io::Result<()> {
    let locomotor = &ai(list, object, module).locomotor_set.locomotors[current];
    let loco = template(ctx, locomotor);
    let pos = list.objects[object].position;
    if loco.downhill_only && pos[2] < goal[2] {
        return Ok(());
    }
    let damage = damage_state(list, object);
    let max_accel = max_acceleration(ctx, locomotor, damage);
    let max = max_speed(ctx, locomotor, damage);
    if desired_speed > max {
        desired_speed = max;
    }
    let brake = braking(ctx, locomotor);
    let actual_speed = forward_speed_2d(list, object, physics(list, object, p));
    let angle = list.objects[object].orientation;
    let mut desired_angle = atan2(goal[1] - pos[1], goal[0] - pos[0]);
    if loco.wander_width_factor != 0.0 {
        let angle_limit = PI / 8.0 * loco.wander_width_factor;
        let locomotor = &mut ai_mut(list, object, module).locomotor_set.locomotors[current];
        if locomotor.flags & OFFSET_INCREASING != 0 {
            locomotor.angle_offset += locomotor.offset_increment * actual_speed;
            if locomotor.angle_offset > angle_limit {
                locomotor.flags &= !OFFSET_INCREASING;
            }
        } else {
            locomotor.angle_offset -= locomotor.offset_increment * actual_speed;
            if locomotor.angle_offset < -angle_limit {
                locomotor.flags |= OFFSET_INCREASING;
            }
        }
        desired_angle = normalize_angle(desired_angle + locomotor.angle_offset)?;
    }
    let rel_angle = normalize_angle(desired_angle - angle)?;
    move_towards_angle(list, ctx, object, module, current, desired_angle)?;
    let quarter_pi = PI / 4.0;
    // The retail binary's `relAngle / QUARTERPI` is the reciprocal
    // multiply: 00-31-22 object 889 frame 1301 has rel BEFF6C7A and
    // coeff 3F229B98, where an f32 division gives 3F229B99.
    let mut angle_coeff = rel_angle.abs() * (1.0 / quarter_pi);
    if angle_coeff > 1.0 {
        angle_coeff = 1.0;
    }
    let mut goal_speed = (1.0 - angle_coeff) * desired_speed;
    let flags = ai(list, object, module).locomotor_set.locomotors[current].flags;
    let slow_down_dist = calc_slow_down_dist(actual_speed, loco.min_speed, brake);
    if on_path_dist_to_goal < slow_down_dist && flags & NO_SLOW_DOWN_AS_APPROACHING_DEST == 0 {
        goal_speed = loco.min_speed;
    }
    let speed_delta = goal_speed - actual_speed;
    if speed_delta != 0.0 {
        let mass = crate::physics::get_mass(list, ctx, object);
        let acceleration = if speed_delta > 0.0 { max_accel } else { -brake };
        let mut accel_force = mass * acceleration;
        let max_force_needed = mass * speed_delta;
        accel_force = clamp_accel_force(accel_force, max_force_needed);
        let dir = unit_direction_2d(&list.objects[object]);
        let force = [accel_force * dir[0], accel_force * dir[1], 0.0];
        apply_motive_force(list, ctx, object, p, force);
    }
    Ok(())
}

/// `moveTowardsPositionClimb`'s turn toward a goal `(dx, dy)` away: the
/// desired angle and, going forward, the angle left to turn. Retail stores
/// the extended `FPATAN` value to `Real` for the desired angle but
/// subtracts the orientation from the unrounded value, rounding the
/// difference once (`fsts`/`fsubs` at 0x607171), as the legs locomotor
/// does.
pub fn climb_turn(dy: f32, dx: f32, angle: f32) -> io::Result<(f32, f32)> {
    Ok((atan2(dy, dx), normalize_angle(atan2_diff(dy, dx, angle))?))
}

/// `moveTowardsPositionClimb`'s `fabs(relAngle) / QUARTERPI`, which
/// retail multiplies by the rounded reciprocal (`fmuls 1.2732395` at
/// 0x6071d1).
pub fn climb_angle_coefficient(rel_angle: f32) -> f32 {
    let quarter_pi = PI / 4.0;
    rel_angle.abs() * (1.0 / quarter_pi)
}

/// `Locomotor::moveTowardsPositionClimb`: climbing infantry set
/// `CLIMBING` once the goal is more than a cell above or below them and
/// clear it once level with it again. While climbing they look at the
/// ground a step toward the goal: a drop makes them back toward it, with
/// the desired angle and speed delta inverted, and a slope slows the
/// climb down. They turn toward the goal at the turn rate and keep a
/// speed that drops the more they have to turn (none past 45 degrees),
/// down to the least speed once within braking distance of the goal,
/// accelerating or braking along their new facing with no more force
/// than they need.
#[allow(clippy::too_many_arguments)]
/// `moveTowardsPositionClimb`'s inlined `Coord3D::normalize` of the flat
/// way to the goal, as the rng build compiles it (`0x6057f9`-`0x60584c`):
/// the square root of y² + x², and each part divided by it unless it is
/// zero (not `Vector3::Normalize`'s `Inv_Sqrt` product).
pub(crate) fn climb_probe_direction(dx: f32, dy: f32) -> [f32; 2] {
    let len = (dy * dy + dx * dx).sqrt();
    if len == 0.0 {
        return [dx, dy];
    }
    [dx / len, dy / len]
}

fn move_towards_position_climb(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
    goal: [f32; 3],
    on_path_dist_to_goal: f32,
    mut desired_speed: f32,
) -> io::Result<()> {
    let locomotor = &ai(list, object, module).locomotor_set.locomotors[current];
    let damage = damage_state(list, object);
    let max_accel = max_acceleration(ctx, locomotor, damage);
    let max = max_speed(ctx, locomotor, damage);
    if desired_speed > max {
        desired_speed = max;
    }
    let brake = braking(ctx, locomotor);
    let min_speed = template(ctx, locomotor).min_speed;
    let pos = list.objects[object].position;
    let dz = pos[2] - goal[2];
    let mut climbing = locomotor.flags & CLIMBING != 0;
    if dz * dz > PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F {
        climbing = true;
    }
    if dz.abs() < 1.0 {
        climbing = false;
    }
    let mut move_backwards = false;
    if climbing {
        // Project the goal horizontally one unit ahead and read the
        // ground there; a drop makes the climb a descent, backed into.
        let delta = climb_probe_direction(goal[0] - pos[0], goal[1] - pos[1]);
        let ground = ground_height(ctx.terrain, delta[0] + pos[0], delta[1] + pos[1]);
        // The source's `0.1` is a double literal, subtracted unrounded
        // (`fsubl` at 0x6070ef).
        if ground < (f64::from(pos[2]) - 0.1) as f32 {
            move_backwards = true;
        }
        let mut ground_slope = (ground - pos[2]).abs();
        if ground_slope < 1.0 {
            ground_slope = 1.0;
        }
        if ground_slope > 1.0 {
            desired_speed /= ground_slope * 4.0;
        }
    }
    let flags = &mut ai_mut(list, object, module).locomotor_set.locomotors[current].flags;
    if climbing {
        *flags |= CLIMBING;
    } else {
        *flags &= !CLIMBING;
    }
    if move_backwards {
        *flags |= MOVING_BACKWARDS;
    } else {
        *flags &= !MOVING_BACKWARDS;
    }
    let angle = list.objects[object].orientation;
    let (mut desired_angle, mut rel_angle) = climb_turn(goal[1] - pos[1], goal[0] - pos[0], angle)?;
    if move_backwards {
        desired_angle = std_angle_diff(desired_angle, PI)?;
        rel_angle = std_angle_diff(desired_angle, angle)?;
    }
    move_towards_angle(list, ctx, object, module, current, desired_angle)?;
    let mut angle_coeff = climb_angle_coefficient(rel_angle);
    if angle_coeff > 1.0 {
        angle_coeff = 1.0;
    }
    let mut goal_speed = (1.0 - angle_coeff) * desired_speed;
    let forward_speed = forward_speed_2d(list, object, physics(list, object, p));
    let actual_speed = if move_backwards {
        -forward_speed
    } else {
        forward_speed
    };
    let slow_down_dist = calc_slow_down_dist(actual_speed, min_speed, brake);
    let flags = ai(list, object, module).locomotor_set.locomotors[current].flags;
    if on_path_dist_to_goal < slow_down_dist && flags & NO_SLOW_DOWN_AS_APPROACHING_DEST == 0 {
        goal_speed = min_speed;
    }
    let mut speed_delta = goal_speed - actual_speed;
    if move_backwards {
        speed_delta = -goal_speed + actual_speed;
    }
    if speed_delta != 0.0 {
        let mass = crate::physics::get_mass(list, ctx, object);
        let acceleration = if move_backwards {
            if speed_delta < 0.0 {
                -max_accel
            } else {
                brake
            }
        } else if speed_delta > 0.0 {
            max_accel
        } else {
            -brake
        };
        let mut accel_force = mass * acceleration;
        let max_force_needed = mass * speed_delta;
        accel_force = clamp_accel_force(accel_force, max_force_needed);
        let dir = unit_direction_2d(&list.objects[object]);
        let force = [accel_force * dir[0], accel_force * dir[1], 0.0];
        apply_motive_force(list, ctx, object, p, force);
    }
    Ok(())
}

/// `Locomotor::maintainCurrentPositionHover`'s stop: toward the least
/// speed, unless the forward speed is within it, with no more force than
/// needed.
pub(super) fn stop_hovering(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
) -> io::Result<()> {
    let locomotor = &ai(list, object, module).locomotor_set.locomotors[current];
    let damage = damage_state(list, object);
    let max_accel = max_acceleration(ctx, locomotor, damage);
    let brake = braking(ctx, locomotor);
    let min_speed = 1.0E-10_f32.max(template(ctx, locomotor).min_speed);
    let actual_speed = forward_speed_2d(list, object, physics(list, object, p));
    let speed_delta = min_speed - actual_speed;
    if speed_delta.abs() > min_speed {
        let mass = crate::physics::get_mass(list, ctx, object);
        let acceleration = if speed_delta > 0.0 { max_accel } else { -brake };
        let mut accel_force = mass * acceleration;
        let max_force_needed = mass * speed_delta;
        accel_force = clamp_accel_force(accel_force, max_force_needed);
        let dir = unit_direction_2d(&list.objects[object]);
        let force = [accel_force * dir[0], accel_force * dir[1], 0.0];
        apply_motive_force(list, ctx, object, p, force);
    }
    Ok(())
}

/// `Locomotor::moveTowardsPositionWheels`: wheels turn only as they move,
/// at no more than the turn speed (at least a quarter of their top speed)
/// past a small turn. A stopped vehicle that can back up does so for a
/// goal behind it (a three point turn when it is far off), and goes on
/// until the goal is ahead, facing away from the goal unless turning. Past
/// a larger turn, a turn that would run off the terrain it can cross
/// turns on the spot, driven with no force. Close to the goal or stuck
/// around it (out of donut time) it brakes, as treads do; far enough off
/// it stops. It accelerates or brakes along its new facing with no more
/// force than it needs.
#[allow(clippy::too_many_arguments)]
fn move_towards_position_wheels(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
    goal: [f32; 3],
    on_path_dist_to_goal: f32,
    mut desired_speed: f32,
) -> io::Result<()> {
    let damage = damage_state(list, object);
    let locomotor = ai(list, object, module).locomotor_set.locomotors[current].clone();
    let loco = template(ctx, &locomotor);
    let max = max_speed(ctx, &locomotor, damage);
    let turn_rate = max_turn_rate(ctx, &locomotor, damage);
    let max_accel = max_acceleration(ctx, &locomotor, damage);
    if desired_speed > max {
        desired_speed = max;
    }
    let mut turn_speed = loco.min_turn_speed;
    let angle = list.objects[object].orientation;
    let pos = list.objects[object].position;
    let mut desired_angle = atan2(goal[1] - pos[1], goal[0] - pos[0]);
    let mut rel_angle = normalize_angle(desired_angle - angle)?;
    let mut move_backwards = false;
    if turn_speed < max / 4.0 {
        turn_speed = max / 4.0;
    }
    let mut actual_speed = forward_speed_2d(list, object, physics(list, object, p));
    let mut do_3_point_turn = false;
    let major_radius = list.objects[object].geometry.major_radius;
    let far = on_path_dist_to_goal > 5.0 * major_radius;
    let mut flags = locomotor.flags;
    if actual_speed == 0.0 {
        flags &= !MOVING_BACKWARDS;
        if loco.can_move_backward && rel_angle.abs() > PI / 2.0 {
            flags |= MOVING_BACKWARDS;
            flags = if far {
                flags | DOING_THREE_POINT_TURN
            } else {
                flags & !DOING_THREE_POINT_TURN
            };
        }
    }
    if flags & MOVING_BACKWARDS != 0 {
        if rel_angle.abs() < PI / 2.0 {
            flags &= !MOVING_BACKWARDS;
        } else {
            move_backwards = true;
            flags = if far {
                flags | DOING_THREE_POINT_TURN
            } else {
                flags & !DOING_THREE_POINT_TURN
            };
            do_3_point_turn = flags & DOING_THREE_POINT_TURN != 0;
            if !do_3_point_turn {
                desired_angle = normalize_angle(desired_angle - PI)?;
                rel_angle = normalize_angle(desired_angle - angle)?;
            }
        }
    }
    ai_mut(list, object, module).locomotor_set.locomotors[current].flags = flags;
    if rel_angle.abs() > PI / 20.0 && desired_speed > turn_speed {
        desired_speed = turn_speed;
    }
    let mut goal_speed = desired_speed;
    if move_backwards {
        actual_speed = -actual_speed;
    }
    let brake = braking(ctx, &locomotor);
    let slow_down_time = actual_speed / brake + 1.0;
    let slow_down_dist = wheels_slow_down_dist(actual_speed, slow_down_time);
    let effective_slow_down_dist = slow_down_dist.max(PATHFIND_CELL_SIZE_F);
    if rel_angle.abs() > PI / 12.0 {
        const PROJECT_FRAMES: f32 = 15.0;
        let distance = PROJECT_FRAMES * (goal_speed + actual_speed) / 2.0;
        let mut turn_factor = ((goal_speed + actual_speed) / 2.0) / turn_speed;
        if turn_factor > 1.0 {
            turn_factor = 1.0;
        }
        // `PROJECT_FRAMES * turnFactor * turnRate / 4`: retail folds the
        // constants into one multiply by `3.75f` after the factor meets the
        // rate (0x6062a2-0x6062a6).
        let turn_amount = turn_factor * turn_rate * (PROJECT_FRAMES / 4.0);
        let target_angle = if rel_angle < 0.0 {
            angle - turn_amount
        } else {
            angle + turn_amount
        };
        let (sin, cos) = crate::art::sin_cos_x87(target_angle);
        let offset = [cos * distance, sin * distance];
        let next_pos = [pos[0] + offset[0], pos[1] + offset[1], pos[2]];
        let half_pos = [pos[0] + offset[0] / 2.0, pos[1] + offset[1] / 2.0, pos[2]];
        if !valid_movement_terrain_on_layer(
            list,
            list.objects[object].layer,
            loco.surfaces,
            half_pos,
        ) || !valid_movement_terrain_on_layer(
            list,
            list.objects[object].layer,
            loco.surfaces,
            next_pos,
        ) {
            let (rotating, _) =
                rotate_obj_around_loco_pivot(list, ctx, object, &locomotor, goal, turn_rate)?;
            physics_mut(list, object, p).turning = rotating;
            apply_motive_force(list, ctx, object, p, [0.0; 3]);
            return Ok(());
        }
    }
    let now = ctx.frame;
    let locomotor = &mut ai_mut(list, object, module).locomotor_set.locomotors[current];
    if on_path_dist_to_goal < effective_slow_down_dist
        && locomotor.flags & (IS_BRAKING | NO_SLOW_DOWN_AS_APPROACHING_DEST) == 0
    {
        locomotor.flags |= IS_BRAKING;
        locomotor.braking_factor = 1.1;
    }
    if on_path_dist_to_goal > PATHFIND_CELL_SIZE_F
        && f64::from(on_path_dist_to_goal) > 2.0 * f64::from(slow_down_dist)
    {
        locomotor.flags &= !IS_BRAKING;
    }
    if on_path_dist_to_goal > 4.0 * PATHFIND_CELL_SIZE_F {
        locomotor.donut_timer = now.wrapping_add(DONUT_TIME_DELAY_FRAMES);
    } else if locomotor.donut_timer < now {
        locomotor.flags |= IS_BRAKING;
    }
    if locomotor.flags & IS_BRAKING != 0 {
        // The factor worked out from the distance is left at 1.
        locomotor.braking_factor = 1.0;
        if slow_down_dist > on_path_dist_to_goal {
            goal_speed = (actual_speed - brake).max(0.0);
        } else if slow_down_dist > on_path_dist_to_goal * 0.75 {
            goal_speed = (actual_speed - brake / 2.0).max(0.0);
        } else {
            goal_speed = actual_speed;
        }
    }
    let braking_factor = locomotor.braking_factor;
    let locomotor = locomotor.clone();
    let mut turn_factor = actual_speed / turn_speed;
    if turn_factor < 0.0 {
        turn_factor = -turn_factor;
    }
    if turn_factor > 1.0 {
        turn_factor = 1.0;
    }
    let turn_amount = turn_factor * turn_rate;
    let toward = if move_backwards && !do_3_point_turn {
        [
            pos[0] - (goal[0] - pos[0]),
            pos[1] - (goal[1] - pos[1]),
            pos[2],
        ]
    } else {
        goal
    };
    let (rotating, _) =
        rotate_obj_around_loco_pivot(list, ctx, object, &locomotor, toward, turn_amount)?;
    physics_mut(list, object, p).turning = rotating;
    let speed_delta = if move_backwards {
        -goal_speed + actual_speed
    } else {
        goal_speed - actual_speed
    };
    if speed_delta != 0.0 {
        let mass = crate::physics::get_mass(list, ctx, object);
        let acceleration = if move_backwards {
            if speed_delta < 0.0 {
                -max_accel
            } else {
                braking_factor * brake
            }
        } else if speed_delta > 0.0 {
            max_accel
        } else {
            -braking_factor * brake
        };
        let mut accel_force = mass * acceleration;
        let max_force_needed = mass * speed_delta;
        accel_force = clamp_accel_force(accel_force, max_force_needed);
        let dir = unit_direction_2d(&list.objects[object]);
        let force = [accel_force * dir[0], accel_force * dir[1], 0.0];
        apply_motive_force(list, ctx, object, p, force);
    }
    Ok(())
}

/// `moveTowardsPositionWheels`' `(actualSpeed/1.5f)*slowDownTime+actualSpeed`:
/// retail multiplies by the rounded reciprocal `2.0f/3` where the source
/// divides by 1.5 (0x606218-0x606224).
fn wheels_slow_down_dist(actual_speed: f32, slow_down_time: f32) -> f32 {
    (actual_speed * (2.0 / 3.0)) * slow_down_time + actual_speed
}

/// `Locomotor::calcMinTurnRadius`: the least speed over the turn rate.
fn calc_min_turn_radius(ctx: &NewObjectContext<'_>, locomotor: &Locomotor, damage: u8) -> f32 {
    let turn_rate = max_turn_rate(ctx, locomotor, damage);
    if turn_rate > 0.0 {
        template(ctx, locomotor).min_speed / turn_rate
    } else {
        BIGNUM
    }
}

/// `Locomotor::maintainCurrentPositionWings`, for a motive object above
/// the terrain: it aims across the circle around the position it holds,
/// at the least speed, its circling radius (or failing that the tightest
/// it can turn) from the position, a negative radius turning it the
/// other way.
pub(crate) fn circle_over_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
) -> io::Result<()> {
    let locomotor = ai(list, object, module).locomotor_set.locomotors[current].clone();
    let loco = template(ctx, &locomotor);
    let mut turn_radius = loco.circling_radius;
    if turn_radius == 0.0 {
        turn_radius = calc_min_turn_radius(ctx, &locomotor, damage_state(list, object));
    }
    let o = &list.objects[object];
    let maintain = locomotor.maintain_pos;
    let (dx, dy) = (maintain[0] - o.position[0], maintain[1] - o.position[1]);
    let near_zero = dx.abs() < TINY_EPSILON && dy.abs() < TINY_EPSILON;
    let mut aim_dir = PI - PI / 8.0;
    if turn_radius < 0.0 {
        turn_radius = -turn_radius;
        aim_dir = -aim_dir;
    }
    // `angleTowardMaintainPos += aimDir` adds to the `FPATAN` result still
    // on the x87 stack, so the sum rounds once (replay 15-07-24's raptor
    // 547 at frame 6725 turns toward 409FCD47, not the twice-rounded
    // 409FCD46).
    let angle = if near_zero {
        o.orientation + aim_dir
    } else {
        atan2_diff(dy, dx, -aim_dir)
    };
    let desired = [
        maintain[0]
            + iron_dunes_core::fast_math::x87_mul_ext(
                turn_radius,
                iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
            ),
        maintain[1]
            + iron_dunes_core::fast_math::x87_mul_ext(
                turn_radius,
                iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
            ),
        maintain[2],
    ];
    let min_speed = loco.min_speed;
    move_towards_position_other(
        list, ctx, object, module, current, p, desired, 0.0, min_speed,
    )
}

/// `Locomotor::moveTowardsPositionHover`: the 2D part, then the
/// `OVER_WATER` flag and model condition follow whether the new position
/// is under water.
#[allow(clippy::too_many_arguments)]
fn move_towards_position_hover(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
    goal: [f32; 3],
    on_path_dist_to_goal: f32,
    desired_speed: f32,
) -> io::Result<()> {
    move_towards_position_other(
        list,
        ctx,
        object,
        module,
        current,
        p,
        goal,
        on_path_dist_to_goal,
        desired_speed,
    )?;
    let position = list.objects[object].position;
    let underwater = match ctx.terrain {
        Some(terrain) => terrain.is_underwater(position[0], position[1])?,
        None => false,
    };
    let flags = &mut ai_mut(list, object, module).locomotor_set.locomotors[current].flags;
    let was = *flags & OVER_WATER != 0;
    if underwater != was {
        if underwater {
            *flags |= OVER_WATER;
        } else {
            *flags &= !OVER_WATER;
        }
        let bit = crate::art::condition_bit("OVER_WATER");
        let o = &mut list.objects[object];
        if underwater {
            o.module_conditions |= bit;
        } else {
            o.module_conditions &= !bit;
        }
    }
    Ok(())
}

/// `Locomotor::moveTowardsPositionOther`: the object turns toward the
/// goal (an ultra-accurate one close enough slides straight there
/// instead) and keeps its speed, down to the least speed within braking
/// distance of the goal unless told not to slow, accelerating or braking
/// along its facing with no more force than it needs.
#[allow(clippy::too_many_arguments)]
fn move_towards_position_other(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
    goal: [f32; 3],
    on_path_dist_to_goal: f32,
    mut desired_speed: f32,
) -> io::Result<()> {
    let locomotor = ai(list, object, module).locomotor_set.locomotors[current].clone();
    let loco = template(ctx, &locomotor);
    let damage = damage_state(list, object);
    let max_accel = max_acceleration(ctx, &locomotor, damage);
    let max = max_speed(ctx, &locomotor, damage);
    if desired_speed > max {
        desired_speed = max;
    }
    let mut goal_speed = desired_speed;
    let actual_speed = forward_speed_2d(list, object, physics(list, object, p));
    let pos = list.objects[object].position;
    let mut dir = unit_direction_2d(&list.objects[object]);
    let slide = goal_speed * loco.ultra_accurate_slide_into_place_factor;
    if locomotor.flags & ULTRA_ACCURATE != 0
        && (goal[1] - pos[1]).abs() <= slide
        && (goal[0] - pos[0]).abs() <= slide
    {
        physics_mut(list, object, p).turning = TURN_NONE;
        dir = [goal[0] - pos[0], goal[1] - pos[1]];
        let len = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
        if len != 0.0 {
            dir = [dir[0] / len, dir[1] / len];
        }
    } else {
        let turn_rate = max_turn_rate(ctx, &locomotor, damage);
        let (rotating, _) =
            rotate_obj_around_loco_pivot(list, ctx, object, &locomotor, goal, turn_rate)?;
        physics_mut(list, object, p).turning = rotating;
    }
    let brake = braking(ctx, &locomotor);
    if locomotor.flags & NO_SLOW_DOWN_AS_APPROACHING_DEST == 0
        && on_path_dist_to_goal < calc_slow_down_dist(actual_speed, loco.min_speed, brake)
    {
        goal_speed = loco.min_speed;
    }
    let speed_delta = goal_speed - actual_speed;
    if speed_delta != 0.0 {
        let mass = crate::physics::get_mass(list, ctx, object);
        let acceleration = if speed_delta > 0.0 { max_accel } else { -brake };
        let mut accel_force = mass * acceleration;
        let max_force_needed = mass * speed_delta;
        accel_force = clamp_accel_force(accel_force, max_force_needed);
        let force = [accel_force * dir[0], accel_force * dir[1], 0.0];
        apply_motive_force(list, ctx, object, p, force);
    }
    Ok(())
}

/// `Locomotor::moveTowardsPositionTreads`: tanks turn toward the goal at
/// the turn rate and keep a speed that drops the more they have to turn
/// (none past 45 degrees), or 60% of their speed within two cells while
/// still turning. Closer than they would coast to a stop (at two thirds
/// of their speed over the time braking takes), they brake, harder the
/// closer, by up to five times; far enough off they stop braking. While
/// braking they slow by their braking past the stopping distance, by
/// half of it past three quarters of it, and otherwise keep their
/// speed. They accelerate or brake along their new facing with no more
/// force than they need.
#[allow(clippy::too_many_arguments)]
fn move_towards_position_treads(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
    goal: [f32; 3],
    on_path_dist_to_goal: f32,
    mut desired_speed: f32,
) -> io::Result<()> {
    let damage = damage_state(list, object);
    let locomotor = ai(list, object, module).locomotor_set.locomotors[current].clone();
    let max = max_speed(ctx, &locomotor, damage);
    if desired_speed > max {
        desired_speed = max;
    }
    let max_accel = max_acceleration(ctx, &locomotor, damage);
    let brake = braking(ctx, &locomotor);
    let turn_rate = max_turn_rate(ctx, &locomotor, damage);
    let (rotating, rel_angle) =
        rotate_obj_around_loco_pivot(list, ctx, object, &locomotor, goal, turn_rate)?;
    physics_mut(list, object, p).turning = rotating;
    let quarter_pi = PI / 4.0;
    let mut angle_coeff = rel_angle.abs() * (1.0 / quarter_pi);
    if angle_coeff > 1.0 {
        angle_coeff = 1.0;
    }
    let pos = list.objects[object].position;
    let (dx, dy) = (pos[0] - goal[0], pos[1] - goal[1]);
    let mut goal_speed = (1.0 - angle_coeff) * desired_speed;
    let actual_speed = forward_speed_2d(list, object, physics(list, object, p));
    let slow_down_time = actual_speed / brake;
    // `(actualSpeed/1.50f)`: retail multiplies by the rounded reciprocal
    // `2.0f/3` (0x605c23).
    let slow_down_dist = (actual_speed * (2.0 / 3.0)) * slow_down_time;
    let near = 2.0 * PATHFIND_CELL_SIZE_F;
    if dx * dx + dy * dy < near * near && f64::from(angle_coeff) > 0.05 {
        goal_speed = actual_speed * 0.6;
    }
    let locomotor = &mut ai_mut(list, object, module).locomotor_set.locomotors[current];
    if on_path_dist_to_goal < slow_down_dist
        && locomotor.flags & (IS_BRAKING | NO_SLOW_DOWN_AS_APPROACHING_DEST) == 0
    {
        locomotor.flags |= IS_BRAKING;
        locomotor.braking_factor = 1.1;
    }
    if on_path_dist_to_goal > PATHFIND_CELL_SIZE_F
        && f64::from(on_path_dist_to_goal) > 2.0 * f64::from(slow_down_dist)
    {
        locomotor.flags &= !IS_BRAKING;
    }
    if locomotor.flags & IS_BRAKING != 0 {
        locomotor.braking_factor = slow_down_dist / on_path_dist_to_goal;
        locomotor.braking_factor *= locomotor.braking_factor;
        if locomotor.braking_factor > MAX_BRAKING_FACTOR {
            locomotor.braking_factor = MAX_BRAKING_FACTOR;
        }
        if slow_down_dist > on_path_dist_to_goal {
            goal_speed = (actual_speed - brake).max(0.0);
        } else if slow_down_dist > on_path_dist_to_goal * 0.75 {
            goal_speed = (actual_speed - brake / 2.0).max(0.0);
        } else {
            goal_speed = actual_speed;
        }
    }
    let braking_factor = locomotor.braking_factor;
    let speed_delta = goal_speed - actual_speed;
    if speed_delta != 0.0 {
        let mass = crate::physics::get_mass(list, ctx, object);
        let acceleration = if speed_delta > 0.0 {
            max_accel
        } else {
            -braking_factor * brake
        };
        let mut accel_force = mass * acceleration;
        let max_force_needed = mass * speed_delta;
        accel_force = clamp_accel_force(accel_force, max_force_needed);
        let dir = unit_direction_2d(&list.objects[object]);
        let force = [accel_force * dir[0], accel_force * dir[1], 0.0];
        apply_motive_force(list, ctx, object, p, force);
    }
    Ok(())
}

/// `if (fabs(accelForce) > fabs(maxForceNeeded)) accelForce =
/// maxForceNeeded;`, as every locomotor compiles it: `fcompp` of
/// |maxForceNeeded| against |accelForce| and `test ah,0x1`, which also
/// takes the branch when the compare is unordered (0x605e23, 0x608f26 in
/// the community build; the same at 0x604850 and 0x60747a in the one
/// tracking the recordings). So a NaN force, from the NaN `m_brakingFactor`
/// a tread locomotor keeps after a 0/0 when it stopped on its goal, becomes
/// `maxForceNeeded`.
fn clamp_accel_force(accel_force: f32, max_force_needed: f32) -> f32 {
    match max_force_needed.abs().partial_cmp(&accel_force.abs()) {
        Some(std::cmp::Ordering::Less) | None => max_force_needed,
        _ => accel_force,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pathfind::layer::PathfindLayer;
    use crate::pathfind::{CellType, PathfindCell, Pathfinder};

    /// In 00-03-45 Scorpion 942 had stopped on its goal earlier, leaving a
    /// NaN `m_brakingFactor` (0/0); at frame 9905 its tread locomotor
    /// braked with that factor. Retail's unordered compare clamps the NaN
    /// force to `maxForceNeeded`, so the tank slows down instead of being
    /// flung to a NaN position and off the map.
    #[test]
    fn a_nan_locomotor_force_is_clamped_to_the_force_needed() {
        assert_eq!(clamp_accel_force(f32::NAN, -2.5), -2.5);
        assert_eq!(clamp_accel_force(-3.0, -2.5), -2.5);
        assert_eq!(clamp_accel_force(1.5, 2.5), 1.5);
        assert_eq!(clamp_accel_force(2.5, -2.5), 2.5);
        assert!(clamp_accel_force(1.0, f32::NAN).is_nan());
    }

    /// `Matrix3D::Rotate_Vector` (0x8b7150) adds row 0's z and y products
    /// before its x product: Kana's missile 413 turning at frame 3516 has
    /// retail's x axis only with that association.
    #[test]
    fn rotate_vector_row_0_adds_the_x_product_last() {
        let v = |b: [u32; 3]| b.map(f32::from_bits);
        let (angle, actual) = try_to_rotate_vector_3d(
            f32::from_bits(0x3D6E4BAE),
            v([0xBF7ED6FB, 0x3DBB3044, 0x3CD7209A]),
            v([0xC0C83FF6, 0x3E2A329A, 0x3ED91EA5]),
        );
        assert_eq!(angle.to_bits(), 0x3D6E4BAE);
        assert_eq!(
            actual.map(f32::to_bits),
            [0xBF7F5888, 0x3D2D97E4, 0x3D6B956C]
        );
    }

    /// `Locomotor::validMovementTerrain` reads the layer the unit is on:
    /// a wheeled unit on a bridge deck must not be pushed off because the
    /// ground cells under the deck are `BridgeImpassable`
    /// (`reference/ea-Locomotor.cpp:993, 1402-1403, 1544`).
    #[test]
    fn a_unit_on_a_bridge_reads_the_deck_not_the_ground_beneath_it() {
        let mut pathfinder = Pathfinder {
            extent_hi: [2, 2],
            cells: vec![
                PathfindCell {
                    kind: CellType::Clear,
                    ..PathfindCell::default()
                };
                9
            ],
            ..Pathfinder::default()
        };
        pathfinder.cells[4].kind = CellType::BridgeImpassable;
        pathfinder.layers[2] = PathfindLayer {
            layer: 2,
            origin: [0, 0],
            size: [3, 3],
            cells: vec![
                PathfindCell {
                    kind: CellType::Clear,
                    ..PathfindCell::default()
                };
                9
            ],
            ..PathfindLayer::default()
        };
        let mut list = ObjectList::default();
        list.pathfinder = pathfinder;
        let ground = surface("GROUND");
        let middle = [15.0, 15.0, 0.0];

        assert!(
            !valid_movement_terrain_on_layer(&list, LAYER_GROUND, ground, middle),
            "the ground cell under the deck blocks the locomotor"
        );
        assert!(
            valid_movement_terrain_on_layer(&list, 2, ground, middle),
            "the deck cell is clear for the unit standing on the bridge"
        );
    }

    /// 05-01-50 object 517 at frame 3398: the missile's forward direction
    /// and braking goal turn by the template's 10-degree rate.  The x87
    /// matrix build keeps the 64-bit `FSIN`/`FCOS` results on the stack;
    /// `buildTransformMatrix` then rounds each operation, and the oracle
    /// prints the resulting transform at frame 3399.
    #[test]
    fn missile_turn_matches_retail_frame_3399() {
        let forward = [
            f32::from_bits(0xBF15_76C9),
            f32::from_bits(0xBF4F_D672),
            0.0,
        ];
        let goal = [
            f32::from_bits(0xC191_8A40),
            f32::from_bits(0xC1AF_60C0),
            f32::from_bits(0xC104_210F),
        ];
        let angle = f32::from_bits(0x3E32_B8C2);
        let (_, actual) = try_to_rotate_vector_3d(angle, forward, goal);
        assert_eq!(
            actual.map(f32::to_bits),
            [0xBF1B_921D, 0xBF46_A7D6, 0xBE2C_F57E]
        );
        let matrix = build_transform_matrix(
            [0x44CA_7269, 0x44E4_1848, 0x4154_F1F0].map(f32::from_bits),
            actual,
        );
        assert_eq!(
            matrix.0.map(|row| row.map(f32::to_bits)),
            [
                [0xBF1B_921D, 0x3F49_8D2D, 0xBDD5_472E, 0x44CA_7269],
                [0xBF46_A7D6, 0xBF1D_D6AB, 0xBE08_2C22, 0x44E4_1848],
                [0xBE2C_F57E, 0x0000_0000, 0x3F7C_5264, 0x4154_F1F0],
            ]
        );
    }
}

#[cfg(test)]
mod invalid_position_tests {
    use super::invalid_position_forces;

    /// Kana frame 7161: a fire wall segment two cells into invalid ground
    /// on each axis, drifting in. The velocity oracle's push is
    /// `41FEA41E`; dividing by the length and then taking the
    /// normalized component times the root (not the root times the mass)
    /// gives `41FEA41D`.
    /// The wheels' braking distance multiplies by `2.0f/3` like retail: a
    /// speed of 0.3 over 6.3999996 frames is 0x3FCA3D72, where dividing by
    /// 1.5 gives 0x3FCA3D70. In the Golden replay that last unit decided
    /// how hard sentry drone 1765 braked at frame 14766.
    #[test]
    fn the_wheels_slow_down_distance_uses_the_rounded_two_thirds() {
        let dist =
            super::wheels_slow_down_dist(f32::from_bits(0x3E99_999A), f32::from_bits(0x40CC_CCCC));
        assert_eq!(dist.to_bits(), 0x3FCA_3D72);
    }

    /// ShockWave batch 13 y3 (Tournament Urban), frame 17558: a Stealth
    /// quad cannon faces `0xA6` (a subnormal angle) with a velocity of
    /// (0, 0x3CCB132A). Retail's `vy` is about 4.1 subnormals; squared on
    /// the x87 stack it gives a speed of 4 (`0x00000004`), so the wheels
    /// turn it by one subnormal (its facing goes 0xA6 -> 0xA5). In `f32`
    /// the square underflows and the speed is 0.
    #[test]
    fn a_subnormal_forward_speed_survives_the_square() {
        let vel_y = f32::from_bits(0x3CCB_132A);
        let dir_y = f32::from_bits(0xA6);
        let speed = super::x87_forward_speed([vel_y, dir_y], &[0.0]);
        assert_eq!(speed.to_bits(), 4);
        // Normal-range speeds are what `f32` gives.
        let speed = super::x87_forward_speed([0.3, 0.8], &[0.25]);
        let (vy, vx) = (0.3f32 * 0.8, 0.25f32);
        assert_eq!(speed, (vy * vy + vx * vx).sqrt());
    }

    #[test]
    fn an_invalid_position_push_matches_the_velocity_oracle() {
        let vel = [f32::from_bits(0xBF52A5ED), f32::from_bits(0xBEA59653), 0.0];
        let (push, correction) = invalid_position_forces(2, 2, 50.0, vel).expect("forces");
        assert_eq!(correction, [20.0, 20.0, 0.0]);
        let push = push.expect("moving in, it is pushed out first");
        assert_eq!(push[0].to_bits(), 0x41FE_A41E);
        assert_eq!(push[1].to_bits(), 0x41FE_A41E);
        let accel = push[0] * (1.0 / 50.0) + correction[0] * (1.0 / 50.0);
        assert_eq!(accel.to_bits(), 0x3F84_AF66);
    }

    /// 366648 frame 10074: fire wall segment 4657, one cell into invalid
    /// ground in x and three in y, drifting in. The rng build divides by
    /// the length (`0x60524d`-`0x605267`), and only the quotient puts the
    /// segment one ulp lower in x at frame 10086, as retail's CRC has it;
    /// the reciprocal gives `BF820B72` and `C043112B`.
    #[test]
    fn an_invalid_position_push_divides_by_the_length() {
        let vel = [
            f32::from_bits(0xBF4F_FC28),
            f32::from_bits(0x3E8C_E28C),
            0.0,
        ];
        let (push, correction) = invalid_position_forces(-1, -3, 50.0, vel).expect("forces");
        assert_eq!(correction, [-10.0, -30.0, 0.0]);
        let push = push.expect("moving in, it is pushed out first");
        assert_eq!(push[0].to_bits(), 0xBF82_0B52);
        assert_eq!(push[1].to_bits(), 0xC043_10FC);
    }
}

#[cfg(test)]
mod blocked_turn_tests {
    use super::move_towards_position;
    use crate::body::BodyGlobals;
    use crate::locomotor::IS_BRAKING;
    use crate::minefield::MinefieldGlobals;
    use crate::module::ModuleState;
    use crate::object::{new_object, set_position, NewObjectContext, ObjectList};
    use crate::pathfind::{self, ai_module};
    use crate::player::{NewGameContext, PlayerList};
    use crate::team::TeamFactory;
    use crate::terrain::Terrain;
    use iron_dunes_core::dict::{Dict, DictValue};
    use iron_dunes_core::random::Random;
    use iron_dunes_data::GameData;
    use iron_dunes_formats::ini::LoadType;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::sides::{SidesInfo, SidesList};

    const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Wheels
  Surfaces = GROUND
  Appearance = FOUR_WHEELS
  Speed = 30
  MinSpeed = 0
  TurnRate = 180
  Acceleration = 100
  Braking = 100
  TurnPivotOffset = -0.5
End
Object Truck
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 50
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 17.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 15.0
End
";

    /// `Locomotor::locoUpdate_moveTowardsPosition` sets `IS_BRAKING` when
    /// the straight distance to the goal is more than twice the on-path
    /// distance, before its blocked branch calls `rotateObjAroundLocoPivot`
    /// (`reference/ea-Locomotor.cpp:1004-1059`), which turns a braking
    /// locomotor in place, not around its pivot (`:2145`). In 00-41-30 at
    /// frame 12847, Listening Outpost 2869 was blocked 15.7 from its goal
    /// with 0.49 left on its path; retail turned it where it stood. The
    /// port turned it with the flags read before the distance check, so
    /// it swung around its pivot and moved.
    #[test]
    fn a_blocked_unit_that_starts_braking_turns_in_place() {
        let mut data = GameData::default();
        data.init_upgrade_center();
        data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for name in ["", "Player_1"] {
            let mut dict = Dict::default();
            let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            set(b"playerName", DictValue::AsciiString(name.into()));
            set(
                b"playerFaction",
                DictValue::AsciiString("FactionAmerica".into()),
            );
            sides.sides.push(SidesInfo {
                dict,
                ..SidesInfo::default()
            });
        }
        sides.validate_sides(&mut keys).unwrap();
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let mut game = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        players.new_game(&mut teams, &mut sides, &mut game).unwrap();
        let height_map = WorldHeightMap {
            width: 41,
            height: 41,
            data: vec![16; 41 * 41],
            boundaries: vec![(40, 40)],
            ..WorldHeightMap::default()
        };
        let terrain = Terrain::new(&height_map, &[], false);
        let mut list = ObjectList::default();
        list.partition.init(&data.global_data, Some(&terrain));
        let mut random = Random::new(1);
        let mut ctx = NewObjectContext {
            things: &data.things,
            locomotors: &data.locomotors,
            players: &mut players,
            teams: &mut teams,
            name_keys: &mut keys,
            random: &mut random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 0,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &data.upgrades,
            commands: &data.commands,
            ai_data: data.active_ai_data(),
            weapons: &data.weapons,
            ocls: &data.ocls,
            fx_lists: &data.fx_lists,
            crates: &data.crates,
            ranks: &data.ranks,
            special_powers: &data.special_powers,
            sciences: &data.sciences,
            armors: &data.armor,
            player_templates: &data.player_templates,
            body: BodyGlobals::new(&data.global_data),
            minefield: MinefieldGlobals::new(&data.global_data),
            terrain: Some(&terrain),
            art: None,
        };
        pathfind::new_map(&mut list, &ctx);
        let truck = data.things.find_index(b"Truck").unwrap();
        let team = ctx.players.players[1].default_team.unwrap();
        let object = new_object(&mut list, &mut ctx, truck, Some(team), 0).unwrap();
        set_position(&mut list, &ctx, object, [205.0, 205.0, 0.0]).unwrap();
        let module = ai_module(&list, object).unwrap();
        let before = list.objects[object].position;
        let angle = list.objects[object].orientation;
        // Blocked and not trying to go faster than it moves, 40 from the
        // goal with half a unit left on its path.
        let mut blocked = true;
        move_towards_position(
            &mut list,
            &ctx,
            object,
            module,
            0,
            [205.0, 245.0, before[2]],
            0.5,
            0.0,
            &mut blocked,
        )
        .unwrap();
        let ai = match &list.objects[object].modules[module].state {
            ModuleState::Ai(ai) => ai,
            _ => unreachable!("an AI module"),
        };
        assert_ne!(
            ai.locomotor_set.locomotors[0].flags & IS_BRAKING,
            0,
            "the goal far off the path sets the braking flag"
        );
        let after = list.objects[object].position;
        assert_eq!(
            (after[0].to_bits(), after[1].to_bits()),
            (before[0].to_bits(), before[1].to_bits()),
            "a braking locomotor turns in place"
        );
        assert!(
            list.objects[object].orientation > angle,
            "it turns toward the goal"
        );
        assert!(blocked, "it is still turning");
    }
}

#[cfg(test)]
mod climb_probe_tests {
    use super::climb_probe_direction;
    use crate::projectile::normalize;

    /// The saboteur climbing in crafted r6-urban-infantry-2v2 at 26409: the
    /// divided probe is not the `Inv_Sqrt` product, and retail reads the
    /// ground at the divided one.
    #[test]
    fn the_climb_probe_divides_by_the_square_root() {
        let (pos, goal) = ([1114.0125_f32, 2286.7197_f32], [1100.5_f32, 2300.5_f32]);
        let (dx, dy) = (goal[0] - pos[0], goal[1] - pos[1]);
        let len = (dy * dy + dx * dx).sqrt();
        assert_eq!(climb_probe_direction(dx, dy), [dx / len, dy / len]);
        let product = normalize([dx, dy, 0.0]);
        assert_ne!(climb_probe_direction(dx, dy), [product[0], product[1]]);
        assert_eq!(climb_probe_direction(0.0, 0.0), [0.0, 0.0]);
    }
}
