// Based on EA's MissileAIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MissileAIUpdate`: a missile released from its launcher, whose engine
//! ignites and which moves to its victim (or a place) until it collides
//! with something or locks on and cheats its way there. Its exhaust and
//! ignition effects are the client's; jamming is not ported, as nothing
//! yet asks for it.
use super::moving::{ai_move_to_object, ai_move_to_position, machine};
use super::{ai, ai_mut, apply_motive_force, highest_layer_for_destination, layer_height};
use crate::art::Matrix3D;
use crate::collide::OBJECT_STATUS_NO_COLLISIONS;
use crate::destroy::destroy_object;
use crate::locomotor::PRECISE_Z_POS;
use crate::module::{CommandSource, ModuleState};
use crate::object::{
    set_position, set_transform_matrix, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
    LAYER_GROUND,
};
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::physics::{self, physics_module};
use crate::projectile::{build_transform_matrix, detonated_damage, normalize};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::weapon::{handle_projectile_detonation, should_projectile_collide_with};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_data::module::{MissileAiUpdateModuleData, ModuleData};
use iron_dunes_data::weapon::WeaponTemplate;
use std::io;

/// `BIGNUM` (`always.h`).
const BIGNUM: f32 = 99999.0;
/// `APPROACH_HEIGHT`.
const APPROACH_HEIGHT: f32 = 10.0;
/// `OBJECT_STATUS_MISSILE_KILLING_SELF`.
const OBJECT_STATUS_MISSILE_KILLING_SELF: u128 = 1 << 39;
/// `OBJECT_STATUS_BRAKING`.
const OBJECT_STATUS_BRAKING: u128 = 1 << 15;

/// `MissileStateType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MissileState {
    Prelaunch,
    /// Released from the launcher, falling.
    Launch,
    /// The engine ignites.
    Ignition,
    /// Flying toward the victim, unable to turn.
    AttackNoTurn,
    /// Flying toward the victim.
    Attack,
    Dead,
    /// Hit the victim (a cheat).
    Kill,
    /// Destroying itself.
    KillSelf,
}

/// `MissileAIUpdate`'s members.
#[derive(Debug, Clone, PartialEq)]
pub struct Missile {
    pub state: MissileState,
    pub state_timestamp: u32,
    pub launcher: ObjectId,
    pub victim: ObjectId,
    /// `m_detonationWeaponTmpl`'s name.
    pub detonation_weapon: Option<NameKey>,
    pub extra_bonus_flags: u32,
    pub is_armed: bool,
    pub fuel_expiration_date: u32,
    pub no_turn_dist_left: f32,
    pub prev_pos: [f32; 3],
    pub max_accel: f32,
    pub is_tracking_target: bool,
    pub original_target_pos: [f32; 3],
    /// `m_framesTillDecoyed`, a frame, 0 for none.
    pub frames_till_decoyed: u32,
    pub no_damage: bool,
}

impl Missile {
    /// The constructor.
    pub(crate) fn new(data: &MissileAiUpdateModuleData, now: u32) -> Self {
        Self {
            state: MissileState::Prelaunch,
            state_timestamp: now,
            launcher: INVALID_ID,
            victim: INVALID_ID,
            detonation_weapon: None,
            extra_bonus_flags: 0,
            is_armed: false,
            fuel_expiration_date: 0,
            no_turn_dist_left: data.initial_distance,
            prev_pos: [0.0; 3],
            max_accel: BIGNUM,
            is_tracking_target: false,
            frames_till_decoyed: 0,
            no_damage: false,
            original_target_pos: [0.0; 3],
        }
    }
}

fn missile(list: &ObjectList, object: usize, module: usize) -> &Missile {
    ai(list, object, module)
        .missile
        .as_ref()
        .expect("a missile")
}

fn missile_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut Missile {
    ai_mut(list, object, module)
        .missile
        .as_mut()
        .expect("a missile")
}

/// The launcher of an AI module that is a missile's.
pub(crate) fn launcher_of(list: &ObjectList, object: usize, module: usize) -> Option<ObjectId> {
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.missile.as_ref().map(|m| m.launcher),
        _ => None,
    }
}

/// `switchToState`.
fn switch_to_state(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    state: MissileState,
) {
    let now = ctx.frame;
    let m = missile_mut(list, object, module);
    if m.state != state {
        m.state = state;
        m.state_timestamp = now;
    }
}

/// `setMaxAcceleration` and `setMaxTurnRate` of the current locomotor.
fn limit_locomotor(list: &mut ObjectList, object: usize, module: usize, accel: f32, turn: f32) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        let locomotor = &mut state.locomotor_set.locomotors[current];
        locomotor.max_accel = accel;
        locomotor.max_turn_rate = turn;
    }
}

/// `getGoalObject`.
fn goal_object(list: &mut ObjectList, object: usize, module: usize) -> Option<usize> {
    let goal = machine(list, object, module).goal_object;
    list.find(goal)
}

/// `FROM_CENTER_2D` squared, to a position.
fn distance_2d_sqr(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    dx * dx + dy * dy
}

/// The distance to the goal the lock and dive distances are held against:
/// to the goal object when it tracks one, else to the goal position.
fn distance_to_goal_sqr(list: &mut ObjectList, object: usize, module: usize) -> f32 {
    let pos = list.objects[object].position;
    let tracking = missile(list, object, module).is_tracking_target;
    match goal_object(list, object, module) {
        Some(goal) if tracking => distance_2d_sqr(pos, list.objects[goal].position),
        _ => distance_2d_sqr(pos, machine(list, object, module).goal_position),
    }
}

/// `projectileLaunchAtObjectOrPosition`, with its launch transform.
#[allow(clippy::too_many_arguments)]
pub(crate) fn launch(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MissileAiUpdateModuleData,
    victim: Option<usize>,
    victim_pos: [f32; 3],
    launcher: usize,
    template: &WeaponTemplate,
    transform: &Matrix3D,
) -> io::Result<()> {
    let launcher_id = list.objects[launcher].id;
    let extra_bonus_flags = list.objects[launcher].weapon_bonus_condition;
    let m = missile_mut(list, object, module);
    m.launcher = launcher_id;
    m.detonation_weapon = Some(template.name_key);
    m.extra_bonus_flags = extra_bonus_flags;
    crate::weapon::position_projectile_for_launch(list, ctx, object, launcher, transform)?;
    fire_at_object_or_position(
        list, ctx, object, module, data, victim, victim_pos, template,
    )
}

/// `projectileFireAtObjectOrPosition`: the push out of the launcher,
/// lifted the steeper the victim is above it, and the move to the victim,
/// or, as a shot at a place, above that place if it locks on.
#[allow(clippy::too_many_arguments)]
fn fire_at_object_or_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MissileAiUpdateModuleData,
    victim: Option<usize>,
    victim_pos: [f32; 3],
    template: &WeaponTemplate,
) -> io::Result<()> {
    let mut initial_vel = data.initial_velocity;
    if data.use_weapon_speed {
        let weapon_speed = template.weapon_speed;
        initial_vel = weapon_speed;
        let state = ai_mut(list, object, module);
        if let Some(current) = state.current_locomotor {
            let locomotor = &mut state.locomotor_set.locomotors[current];
            locomotor.max_speed = weapon_speed;
            locomotor.max_accel = weapon_speed;
            state.missile.as_mut().expect("a missile").max_accel = weapon_speed;
        }
    }
    let pos = list.objects[object].position;
    let delta_z = victim_pos[2] - pos[2];
    let (dx, dy) = (victim_pos[0] - pos[0], victim_pos[1] - pos[1]);
    let mut xy_dist = (dx * dx + dy * dy).sqrt();
    if xy_dist < 1.0 {
        xy_dist = 1.0;
    }
    let z_factor = if delta_z > 0.0 {
        delta_z / xy_dist
    } else {
        0.0
    };
    let mut dir = normalize(physics::x_vector(&list.objects[object]));
    dir[2] += 2.0 * z_factor;
    let dir = normalize(dir);
    if let Some(p) = physics_module(list, ctx, object) {
        if initial_vel > 0.0 {
            let ModuleState::Physics(physics) = &list.objects[object].modules[p].state else {
                unreachable!("a physics module");
            };
            let force_mag = physics.mass * initial_vel;
            let force = dir.map(|c| force_mag * c);
            apply_motive_force(list, ctx, object, p, force);
        }
    }
    let m = build_transform_matrix(pos, dir);
    set_transform_matrix(list, ctx, object, &m)?;
    switch_to_state(list, ctx, object, module, MissileState::Launch);
    missile_mut(list, object, module).is_tracking_target = false;
    let source = CommandSource::Ai;
    let followed = victim.filter(|_| data.try_to_follow_target);
    if let Some(v) = followed {
        let (position, id) = (list.objects[v].position, list.objects[v].id);
        machine(list, object, module).goal_position = position;
        ai_move_to_object(list, ctx, object, module, v, source)?;
        let m = missile_mut(list, object, module);
        m.original_target_pos = position;
        // Remembered: if the target dies, it does something cool.
        m.is_tracking_target = true;
        m.victim = id;
    } else {
        let mut initial_pos = victim_pos;
        let m = missile_mut(list, object, module);
        m.original_target_pos = victim_pos;
        if data.lock_distance > 0.0 {
            initial_pos[2] += APPROACH_HEIGHT;
        }
        ai_move_to_position(list, ctx, object, module, initial_pos, source)?;
        missile_mut(list, object, module).victim = INVALID_ID;
    }
    let victim_id = victim.map_or(INVALID_ID, |v| list.objects[v].id);
    ai_mut(list, object, module).current_victim = victim_id;
    let position = list.objects[object].position;
    missile_mut(list, object, module).prev_pos = position;
    Ok(())
}

/// `MissileAIUpdate::projectileNowJammed` (its `m_isJammed` is never set,
/// so it always runs): it shows `JAMMED` and loses its victim, heading
/// instead for a place scattered from the victim it tracks, or from its
/// goal position, by whole random amounts up to the data's scatter (the
/// original passes reals for integers), on the highest layer there.
pub(crate) fn projectile_now_jammed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let Some(ModuleData::MissileAiUpdate(data)) =
        crate::upgrade::module_data(list, ctx, object, module)
    else {
        return Ok(());
    };
    list.objects[object].module_conditions |= crate::art::condition_bit("JAMMED");
    let tracking = missile(list, object, module).is_tracking_target;
    let mut target = match goal_object(list, object, module) {
        Some(goal) if tracking => list.objects[goal].position,
        _ => machine(list, object, module).goal_position,
    };
    let scatter = data.distance_scatter_when_jammed as i32;
    target[0] += ctx.random.inclusive_i32(-scatter, scatter) as f32;
    target[1] += ctx.random.inclusive_i32(-scatter, scatter) as f32;
    let layer = highest_layer_for_destination(list, ctx, target)?;
    target[2] = layer_height(list, ctx, target[0], target[1], layer)?;
    machine(list, object, module).goal_object = INVALID_ID;
    ai_move_to_position(list, ctx, object, module, target, CommandSource::Ai)?;
    let m = missile_mut(list, object, module);
    m.is_tracking_target = false;
    m.original_target_pos = target;
    m.victim = INVALID_ID;
    Ok(())
}

/// `projectileHandleCollision`, with `other` or (with none) the ground: an
/// unarmed warhead is inert, the ground well above the goal and away from
/// it is passed, and what it should not hit is ignored; a
/// `GarrisonHitKillCount` missile that hits an occupied, garrisonable
/// building without its clearance immunity kills up to that many eligible
/// riders through the shared branch, destroying itself instead of
/// detonating; otherwise it detonates and collides no more.
pub(crate) fn handle_collision(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    other: Option<usize>,
) -> io::Result<()> {
    let m = missile(list, object, module);
    if !m.is_armed {
        return Ok(());
    }
    let (launcher, victim, weapon) = (m.launcher, m.victim, m.detonation_weapon);
    match other {
        None => {
            let goal = machine(list, object, module).goal_position;
            let pos = list.objects[object].position;
            let delta = [0, 1, 2].map(|i| pos[i] - goal[i]);
            if delta[2] > PATHFIND_CELL_SIZE_F
                && (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt()
                    > 3.0 * PATHFIND_CELL_SIZE_F
            {
                return Ok(());
            }
        }
        Some(other) => {
            let launcher = list.find(launcher);
            let weapon = weapon.and_then(|k| ctx.weapons.get(k));
            let weapon = weapon.expect("a launched missile's weapon");
            if !should_projectile_collide_with(list, ctx, weapon, launcher, object, other, victim)?
            {
                return Ok(());
            }
            let Some(ModuleData::MissileAiUpdate(data)) =
                crate::upgrade::module_data(list, ctx, object, module)
            else {
                unreachable!("a missile's data");
            };
            let (count, required, forbidden) = (
                data.garrison_hit_kill_count as usize,
                data.garrison_hit_kill_kind_of,
                data.garrison_hit_kill_kind_of_not,
            );
            if crate::projectile::clear_garrison(
                list, ctx, object, launcher, other, count, required, forbidden,
            )? {
                return Ok(());
            }
        }
    }
    detonate(list, ctx, object, module)?;
    list.objects[object].status |= OBJECT_STATUS_NO_COLLISIONS;
    Ok(())
}

/// `detonate`: the weapon's shot where it is, and, if the weapon says so
/// or there is none, its own death; it is destroyed a little later.
fn detonate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let m = missile(list, object, module);
    let (weapon, extra, no_damage) = (m.detonation_weapon, m.extra_bonus_flags, m.no_damage);
    if let Some(weapon) = weapon.and_then(|k| ctx.weapons.get(k)) {
        let pos = list.objects[object].position;
        handle_projectile_detonation(list, ctx, weapon, object, pos, extra)?;
        if weapon.die_on_detonate {
            detonated_damage(list, ctx, object)?;
        }
    } else if !no_damage {
        detonated_damage(list, ctx, object)?;
    }
    // Delayed for the contrail to catch up.
    switch_to_state(list, ctx, object, module, MissileState::KillSelf);
    list.objects[object].status |= OBJECT_STATUS_MISSILE_KILLING_SELF;
    Ok(())
}

/// `doKillSelfState`: held the module's frames (the contrail again), then
/// it is killed, if its Die modules should have their say, or destroyed.
fn do_kill_self_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MissileAiUpdateModuleData,
) -> io::Result<()> {
    let m = missile(list, object, module);
    if m.state_timestamp > ctx.frame.wrapping_sub(data.kill_self_delay) {
        return Ok(());
    }
    if m.detonation_weapon.is_some() {
        if data.detonate_calls_kill {
            crate::death::kill(list, ctx, object)?;
        } else {
            destroy_object(list, ctx, object)?;
        }
    }
    switch_to_state(list, ctx, object, module, MissileState::Dead);
    Ok(())
}

/// `doIgnitionState`: the warhead is armed and the fuel starts to burn.
fn do_ignition_state(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MissileAiUpdateModuleData,
) {
    let max_accel = missile(list, object, module).max_accel;
    limit_locomotor(list, object, module, max_accel, 0.0);
    let now = ctx.frame;
    let m = missile_mut(list, object, module);
    m.is_armed = true;
    m.fuel_expiration_date = if data.fuel_lifetime != 0 {
        now + data.fuel_lifetime
    } else {
        0x7fff_ffff
    };
    switch_to_state(list, ctx, object, module, MissileState::AttackNoTurn);
}

/// `doAttackState`: out of fuel, it detonates if it should, or coasts;
/// within the lock distance of its goal (half that for a place, then going
/// for the original place) it goes for the kill; within the dive distance
/// of the goal position it ignores its preferred height. The no-turn
/// distance covered, it may turn, and with its tracked target gone, it
/// gives up.
fn do_attack_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MissileAiUpdateModuleData,
    turn_ok: bool,
) -> io::Result<()> {
    let m = missile(list, object, module);
    let max_accel = m.max_accel;
    if ctx.frame >= m.fuel_expiration_date {
        if data.detonate_on_no_fuel {
            return detonate(list, ctx, object, module);
        }
        limit_locomotor(list, object, module, 0.0, 0.0);
    } else {
        let turn = if turn_ok { BIGNUM } else { 0.0 };
        limit_locomotor(list, object, module, max_accel, turn);
    }
    if data.lock_distance > 0.0 {
        let tracking = missile(list, object, module).is_tracking_target;
        let distance = distance_to_goal_sqr(list, object, module);
        let mut lock = data.lock_distance;
        if !tracking {
            // An immobile or ground target: half the lock distance.
            lock *= 0.5;
        }
        lock *= lock;
        if distance < lock {
            if !tracking {
                // A place: on to the original goal.
                let original = missile(list, object, module).original_target_pos;
                let source = CommandSource::Ai;
                ai_move_to_position(list, ctx, object, module, original, source)?;
            }
            switch_to_state(list, ctx, object, module, MissileState::Kill);
            return Ok(());
        }
    }
    let state = ai(list, object, module);
    if let Some(current) = state.current_locomotor {
        if state.locomotor_set.locomotors[current].preferred_height > 0.0 {
            // Close enough to the target to ignore its preferred height?
            let pos = list.objects[object].position;
            let goal = machine(list, object, module).goal_position;
            let distance = distance_2d_sqr(pos, goal);
            if distance < data.dive_distance * data.dive_distance {
                let state = ai_mut(list, object, module);
                state.locomotor_set.locomotors[current].flags |= PRECISE_Z_POS;
            }
        }
    }
    if missile(list, object, module).no_turn_dist_left <= 0.0 {
        switch_to_state(list, ctx, object, module, MissileState::Attack);
    }
    target_gone_check(list, ctx, object, module);
    Ok(())
}

/// With a tracked target gone, `airborneTargetGone`: it cannot retarget,
/// as the weapon that fired it judged what it may hit, so it runs out of
/// gas.
fn target_gone_check(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let tracking = missile(list, object, module).is_tracking_target;
    if tracking && goal_object(list, object, module).is_none() {
        airborne_target_gone(list, ctx, object, module);
    }
}

fn airborne_target_gone(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    missile_mut(list, object, module).fuel_expiration_date = ctx.frame;
    switch_to_state(list, ctx, object, module, MissileState::KillSelf);
}

/// `doKillState`: braking is the locomotor's flag to cheat and move
/// straight to the target, so that it hits. Its move finished, it
/// detonates, on its goal object if that is within its top speed, and if
/// not moves to it again.
fn do_kill_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MissileAiUpdateModuleData,
) -> io::Result<()> {
    if ctx.frame >= missile(list, object, module).fuel_expiration_date {
        if data.detonate_on_no_fuel {
            return detonate(list, ctx, object, module);
        }
        // Kill state missiles should not be allowed to live forever.
        airborne_target_gone(list, ctx, object, module);
        return Ok(());
    }
    list.objects[object].status |= OBJECT_STATUS_BRAKING;
    let max_accel = missile(list, object, module).max_accel;
    limit_locomotor(list, object, module, max_accel, BIGNUM);
    if ai(list, object, module).is_idle() {
        if let Some(goal) = goal_object(list, object, module) {
            let state = ai(list, object, module);
            let close_enough = state.current_locomotor.map_or(1.0, |current| {
                super::locomotion::max_speed(ctx, &state.locomotor_set.locomotors[current], 0)
            });
            let distance =
                physics::bounding_sphere_distance_sqr(&list.objects[object], &list.objects[goal]);
            if distance < close_enough * close_enough {
                let pos = list.objects[goal].position;
                set_position(list, ctx, object, pos)?;
                detonate(list, ctx, object, module)?;
            } else {
                ai_move_to_object(list, ctx, object, module, goal, CommandSource::Ai)?;
            }
        } else {
            detonate(list, ctx, object, module)?;
        }
    }
    target_gone_check(list, ctx, object, module);
    Ok(())
}

/// `MissileAIUpdate::update`: it counts the no-turn distance flown since
/// ignition; under the world it goes away; it acts on its state and runs
/// the AI update. Passing down through a bridge's layer while armed, it
/// detonates on the bridge. It must not sleep.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MissileAiUpdateModuleData,
) -> io::Result<u32> {
    let new_pos = list.objects[object].position;
    let m = missile_mut(list, object, module);
    if m.no_turn_dist_left > 0.0 && m.state >= MissileState::Ignition {
        let d = [0, 1, 2].map(|i| new_pos[i] - m.prev_pos[i]);
        m.no_turn_dist_left -= (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        m.prev_pos = new_pos;
    }
    // Marked to divert to countermeasures, it goes when the time comes.
    let decoyed = m.frames_till_decoyed;
    if decoyed != 0 && decoyed <= ctx.frame {
        m.frames_till_decoyed = 0;
        m.no_damage = true;
        let victim = m.victim;
        if let Some(victim) = list.find(victim) {
            let flare = crate::countermeasures::countermeasure_to_divert_to(list, ctx, victim);
            if let Some(flare) = list.find(flare) {
                let (position, id) = (list.objects[flare].position, list.objects[flare].id);
                machine(list, object, module).goal_position = position;
                ai_move_to_object(list, ctx, object, module, flare, CommandSource::Ai)?;
                let m = missile_mut(list, object, module);
                m.original_target_pos = position;
                m.is_tracking_target = true;
                m.victim = id;
            }
        }
    }
    if new_pos[2] < 0.0 {
        destroy_object(list, ctx, object)?;
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    match missile(list, object, module).state {
        MissileState::Prelaunch | MissileState::Dead => {
            limit_locomotor(list, object, module, 0.0, 0.0);
        }
        MissileState::Launch => {
            limit_locomotor(list, object, module, 0.0, 0.0);
            let since = ctx
                .frame
                .wrapping_sub(missile(list, object, module).state_timestamp);
            if since >= data.ignition_delay {
                do_ignition_state(list, ctx, object, module, data);
            }
        }
        MissileState::Ignition => do_ignition_state(list, ctx, object, module, data),
        MissileState::AttackNoTurn => do_attack_state(list, ctx, object, module, data, false)?,
        MissileState::Attack => do_attack_state(list, ctx, object, module, data, true)?,
        MissileState::Kill => do_kill_state(list, ctx, object, module, data)?,
        MissileState::KillSelf => do_kill_self_state(list, ctx, object, module, data)?,
    }
    super::update(list, ctx, object, module)?;
    let old_layer = list.objects[object].layer;
    let pos = list.objects[object].position;
    let new_layer = highest_layer_for_destination(list, ctx, pos)?;
    list.objects[object].layer = new_layer;
    if missile(list, object, module).is_armed
        && old_layer != LAYER_GROUND
        && new_layer == LAYER_GROUND
    {
        let tmp = [pos[0], pos[1], 9999.0];
        if highest_layer_for_destination(list, ctx, tmp)? == old_layer {
            // Slightly above the bridge, to account for fudge and sloppy art.
            const FUDGE: f32 = 2.0;
            let z = layer_height(list, ctx, tmp[0], tmp[1], old_layer)? + FUDGE;
            set_position(list, ctx, object, [tmp[0], tmp[1], z])?;
            detonate(list, ctx, object, module)?;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}
