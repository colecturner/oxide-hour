// Based on EA's ToppleUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ToppleUpdate`: trees, sandbags and the like that a crusher knocks
//! over, falling about the axis across the direction they were pushed.

use crate::art::{condition_bit, object_transform};
use crate::body::{attempt_damage, DamageInfo};
use crate::fx_events::FxCause;
use crate::object::{
    new_object, set_orientation, set_position, set_transform_matrix, NewObjectContext, ObjectId,
    ObjectList,
};
use crate::pathfind::remove_object_from_pathfind_map;
use crate::update::{UpdateRef, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::module_data;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::module::{ModuleData, ToppleUpdateModuleData};
use oxide_hour_map::map_object::normalize_angle;
use std::io;

const PI: f32 = std::f32::consts::PI;

/// `ANGULAR_LIMIT`: a little short of a right angle.
const ANGULAR_LIMIT: f32 = PI / 2.0 - PI / 64.0;

/// `ToppleState`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToppleState {
    #[default]
    Upright,
    Falling,
    Down,
}

/// `ToppleUpdate`'s state, as its constructor leaves it until toppled.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Topple {
    pub state: ToppleState,
    pub angular_velocity: f32,
    pub angular_acceleration: f32,
    pub angular_accumulation: f32,
    pub topple_direction: [f32; 3],
    pub options: u32,
    /// `m_numAngleDeltaX` and `m_angleDeltaX`: the frames left to turn
    /// about z, and by how much each.
    pub num_angle_delta_x: i32,
    pub angle_delta_x: f32,
    pub stump_id: ObjectId,
}

fn topple(list: &mut ObjectList, object: usize, module: usize) -> &mut Topple {
    match &mut list.objects[object].modules[module].state {
        crate::module::ModuleState::Topple(t) => t,
        _ => unreachable!("a ToppleUpdate module"),
    }
}

/// `stdAngleDiff`.
fn std_angle_diff(a1: f32, a2: f32) -> io::Result<f32> {
    normalize_angle(a1 - a2)
}

/// `angleClosestTo`: of two angles, normalized, the one nearer the
/// desired one (the second on a tie).
fn angle_closest_to(a1: f32, a2: f32, desired: f32) -> io::Result<f32> {
    let (a1, a2) = (normalize_angle(a1)?, normalize_angle(a2)?);
    Ok(
        if std_angle_diff(desired, a1)?.abs() < std_angle_diff(desired, a2)?.abs() {
            a1
        } else {
            a2
        },
    )
}

/// `Object::topple`: an object with a `ToppleUpdate` still upright
/// starts to fall (`applyTopplingForce`). Not dead, it wakes every frame;
/// `KillWhenStartToppling` instead puts it back to sleep forever and
/// kills it.
/// The direction is normalized; a named object's, which a script may
/// set, is not ported. The fall's speed and acceleration are the
/// initial percentages of the speed. A fence (toppling left or right
/// only) falls the side nearer the direction and leaves the
/// pathfinder's map now. It turns about z, over as many frames as the
/// fall's first half takes at its speed (at least one), to lie across
/// the direction; it is toppled (a model condition), and a tree leaves
/// its stump, neutral, where it stood, burned if it was. Its sway, the
/// FX and shadows are the client's.
pub(crate) fn topple_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    direction: [f32; 3],
    speed: f32,
    options: u32,
) -> io::Result<()> {
    let Some(module) = (0..list.objects[object].modules.len()).find(|&m| {
        matches!(
            list.objects[object].modules[m].state,
            crate::module::ModuleState::Topple(_)
        )
    }) else {
        return Ok(());
    };
    if topple(list, object, module).state != ToppleState::Upright {
        return Ok(());
    }
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    let Some(ModuleData::ToppleUpdate(d)) = module_data(list, ctx, object, module) else {
        unreachable!("a ToppleUpdate module");
    };
    let d: &ToppleUpdateModuleData = d;
    set_wake(list, ctx, object, module, UPDATE_SLEEP_NONE);
    if d.kill_when_start_toppled {
        set_wake(list, ctx, object, module, UPDATE_SLEEP_FOREVER);
        crate::death::kill(list, ctx, object)?;
        return Ok(());
    }
    let mut dir = direction;
    let len = f64::from(dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt() as f32;
    if len != 0.0 {
        dir = dir.map(|v| v / len);
    }
    // adjustToppleDirection.
    if let Some(e) = &list.scripts {
        if let Some(&to) = e.topple_directions.get(&list.objects[object].name) {
            let len = f64::from(to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt() as f32;
            dir = if len != 0.0 { to.map(|v| v / len) } else { to };
        }
    }
    let angular_velocity = speed * d.initial_velocity_percent;
    let cur_angle_x = normalize_angle(list.objects[object].orientation)?;
    let mut topple_angle = normalize_angle(oxide_hour_core::fast_math::x87_atan2(dir[1], dir[0]))?;
    if d.topple_left_or_right_only {
        topple_angle =
            angle_closest_to(cur_angle_x + PI / 2.0, cur_angle_x - PI / 2.0, topple_angle)?;
        dir[0] = oxide_hour_core::fast_math::x87_cos(topple_angle);
        dir[1] = oxide_hour_core::fast_math::x87_sin(topple_angle);
        remove_object_from_pathfind_map(list, ctx, object)?;
    }
    let desired_angle_x = angle_closest_to(
        topple_angle + PI / 2.0,
        topple_angle - PI / 2.0,
        cur_angle_x,
    )?;
    let mut num = crate::partition::real_to_int_floor(ANGULAR_LIMIT / (angular_velocity * 2.0));
    if num < 1 {
        num = 1;
    }
    let t = topple(list, object, module);
    t.topple_direction = dir;
    t.angular_velocity = angular_velocity;
    t.angular_acceleration = speed * d.initial_accel_percent;
    t.state = ToppleState::Falling;
    t.options = options;
    t.num_angle_delta_x = num;
    t.angle_delta_x = (desired_angle_x - cur_angle_x) / num as f32;
    list.objects[object].module_conditions |= condition_bit("TOPPLED");
    // `FXList::doFXObj(d->m_toppleFX, getObject())`: the client's.
    let topple_fx = d.topple_fx;
    crate::fx_events::record_fx_obj(list, ctx, topple_fx, FxCause::Topple, object, 0);
    if !d.stump_name.is_empty() {
        let Some(template) = ctx.things.find_index(&d.stump_name) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a topple's stump names no template",
            ));
        };
        let stump = new_object(list, ctx, template, None, 0)?;
        let (pos, angle) = (
            list.objects[object].position,
            list.objects[object].orientation,
        );
        set_position(list, ctx, stump, pos)?;
        set_orientation(list, ctx, stump, angle)?;
        topple(list, object, module).stump_id = list.objects[stump].id;
        let burned = condition_bit("BURNED");
        if list.objects[object].module_conditions & burned != 0 {
            list.objects[stump].module_conditions |= burned;
        }
    }
    Ok(())
}

/// `UpdateModule::setWakeFrame` for the module, from outside its update.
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
        UpdateRef { object, module },
        ctx.frame,
        delay,
        phase,
    );
}

/// `deathByToppling`: toppled things may have their own die modules.
fn death_by_toppling(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    /// `HUGE_DAMAGE_AMOUNT`.
    const HUGE_DAMAGE_AMOUNT: f32 = 999_999.0;
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "TOPPLED")
            .expect("a death type"),
        source: None,
        amount: HUGE_DAMAGE_AMOUNT,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info)
}

/// `ToppleUpdate::update`: upright or down, it sleeps forever. Falling,
/// it first turns about z for its frames left, then falls about the
/// axis across its direction by its speed, up to the limit. Reaching
/// the limit falling, it bounces back by its bounce percentage (the
/// bounce FX is the client's), or stops if too slow or told not to
/// bounce, which kills it (its rubble reoriented if it says so) or its
/// stump with `DEATH_TOPPLED`; short of it, it speeds up. Every frame.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &ToppleUpdateModuleData,
) -> io::Result<u32> {
    const VELOCITY_BOUNCE_LIMIT: f32 = 0.01;
    // Slower than this, a bounce plays no FX.
    const VELOCITY_BOUNCE_SOUND_LIMIT: f32 = 0.03;
    const TOPPLE_OPTIONS_NO_BOUNCE: u32 = 1;
    const TOPPLE_OPTIONS_NO_FX: u32 = 2;
    let t = topple(list, object, module).clone();
    if t.state != ToppleState::Falling {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if t.num_angle_delta_x != 0 {
        let mut xfrm = object_transform(list, object);
        xfrm.pre_rotate_z(t.angle_delta_x);
        set_transform_matrix(list, ctx, object, &xfrm)?;
        topple(list, object, module).num_angle_delta_x -= 1;
    }
    let mut vel = t.angular_velocity;
    if t.angular_accumulation + vel > ANGULAR_LIMIT {
        vel = ANGULAR_LIMIT - t.angular_accumulation;
    }
    let mut xfrm = object_transform(list, object);
    xfrm.pre_rotate_x(-vel * t.topple_direction[1]);
    xfrm.pre_rotate_y(vel * t.topple_direction[0]);
    set_transform_matrix(list, ctx, object, &xfrm)?;
    let t = topple(list, object, module);
    t.angular_accumulation += vel;
    if t.angular_accumulation >= ANGULAR_LIMIT && t.angular_velocity > 0.0 {
        t.angular_velocity *= -data.bounce_velocity_percent;
        if t.options & TOPPLE_OPTIONS_NO_BOUNCE != 0
            || t.angular_velocity.abs() < VELOCITY_BOUNCE_LIMIT
        {
            t.angular_velocity = 0.0;
            t.state = ToppleState::Down;
            let stump = t.stump_id;
            if data.kill_when_toppled {
                death_by_toppling(list, ctx, object)?;
                if data.reorient_toppled_rubble {
                    let height = crate::ai::max_height_above_position(&list.objects[object]);
                    let pos = object_transform(list, object).transform_vector([0.0, 0.0, height]);
                    set_position(list, ctx, object, pos)?;
                    let angle = list.objects[object].orientation;
                    set_orientation(list, ctx, object, angle)?;
                }
            }
            if data.kill_stump_when_toppled {
                if let Some(stump) = list.find(stump) {
                    death_by_toppling(list, ctx, stump)?;
                }
            }
        } else if t.angular_velocity.abs() >= VELOCITY_BOUNCE_SOUND_LIMIT
            && t.options & TOPPLE_OPTIONS_NO_FX == 0
        {
            // A bounce fast enough for its FX: `FXList::doFXObj(
            // d->m_bounceFX, obj)`, the client's.
            crate::fx_events::record_fx_obj(list, ctx, data.bounce_fx, FxCause::Topple, object, 0);
        }
    } else {
        t.angular_velocity += t.angular_acceleration;
    }
    Ok(UPDATE_SLEEP_NONE)
}
