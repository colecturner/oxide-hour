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
use oxide_hour_core::fast_math::inv_sqrt;
use oxide_hour_core::name_key::NameKey;
use oxide_hour_data::module::{
    MissileAiUpdateModuleData, ModuleData, NeutronMissileUpdateModuleData,
};
use oxide_hour_data::weapon::WeaponTemplate;
use std::f32::consts::FRAC_PI_2;
use std::io;

/// `BIGNUM` (`always.h`).
const BIGNUM: f32 = 99999.0;
/// `APPROACH_HEIGHT`.
const APPROACH_HEIGHT: f32 = 10.0;
/// `OBJECT_STATUS_MISSILE_KILLING_SELF`.
pub(crate) const OBJECT_STATUS_MISSILE_KILLING_SELF: u128 = 1 << 39;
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
    // The second inlined `Normalize` adds the raised z² last
    // (0x6a4638-0x6a464c), unlike the first (0x6a4598-0x6a45a8).
    let dir = crate::projectile::normalize_out_of_line(dir);
    if let Some(p) = physics_module(list, ctx, object) {
        if initial_vel > 0.0 {
            let force_mag = crate::physics::get_mass(list, ctx, object) * initial_vel;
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
                // Summed (y² + z²) + x² (0x6a48e8-0x6a48fc).
                && (delta[1] * delta[1] + delta[2] * delta[2] + delta[0] * delta[0]).sqrt()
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
        handle_projectile_detonation(list, ctx, weapon, object, pos, extra, !no_damage)?;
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
    if crate::ai::is_idle_now(list, object, module) {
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
        // Summed (z² + y²) + x² (0x6a51ed-0x6a51fd).
        m.no_turn_dist_left -= (d[2] * d[2] + d[1] * d[1] + d[0] * d[0]).sqrt();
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

/// `NeutronMissileUpdate::MissileStateType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NeutronMissileState {
    Prelaunch,
    /// Released from the launcher, waiting for its first update.
    Launch,
    /// Flying toward the intermediate point and then the target.
    Attack,
    Dead,
}

/// `NeutronMissileUpdate`'s members. The original keeps the delivery decal,
/// the exhaust template and the client-only instance matrix in this module;
/// the decal and drawable are client state and are not modelled.
///
/// `ModuleState::NeutronMissile` owns it; `module.rs` makes it with
/// [`NeutronMissile::new`], and the weapon, frame and collision dispatchers
/// pass it to [`launch_neutron_missile`], [`update_neutron_missile`] and
/// [`neutron_missile_collision`].
#[derive(Debug, Clone, PartialEq)]
pub struct NeutronMissile {
    pub state: NeutronMissileState,
    pub state_timestamp: u32,
    pub target_pos: [f32; 3],
    /// `m_intermedPos`: the target plus `TargetFromDirectlyAbove`.
    pub intermed_pos: [f32; 3],
    /// `m_launcherID`.
    pub launcher: ObjectId,
    pub accel: [f32; 3],
    pub vel: [f32; 3],
    pub is_launched: bool,
    /// The warhead is armed once `doLaunch` has run.
    pub is_armed: bool,
    /// The straight flight distance left before the missile may turn.
    pub no_turn_dist_left: f32,
    pub reached_intermediate_pos: bool,
    pub frame_at_launch: u32,
    pub height_at_launch: f32,
    /// The launcher's projectile-launch transform resolved by the caller.
    /// `None` falls back to [`Self::launch_attach`], then to the launcher's
    /// object transform, the original's identity attach transform.
    pub launch_transform: Option<Matrix3D>,
    /// The launcher's weapon slot and barrel, whose launch offset retail
    /// resolves at the first update with `TURRET_INVALID`.
    pub launch_attach: Option<(usize, usize)>,
}

impl NeutronMissile {
    /// `NeutronMissileUpdate::NeutronMissileUpdate`.
    pub fn new(data: &NeutronMissileUpdateModuleData, now: u32) -> Self {
        Self {
            state: NeutronMissileState::Prelaunch,
            state_timestamp: now,
            target_pos: [0.0; 3],
            intermed_pos: [0.0; 3],
            launcher: INVALID_ID,
            accel: [0.0; 3],
            vel: [0.0; 3],
            is_launched: false,
            is_armed: false,
            no_turn_dist_left: data.initial_dist,
            reached_intermediate_pos: true,
            frame_at_launch: 0,
            height_at_launch: 0.0,
            launch_transform: None,
            launch_attach: None,
        }
    }

    /// `NeutronMissileUpdate::onDie`: the original only clears its delivery
    /// decal, which is client state.
    pub fn on_die(&mut self) {}
}

/// `STRAIGHT_DOWN_SLOW_FACTOR`.
const STRAIGHT_DOWN_SLOW_FACTOR: f32 = 0.5;

fn sqr(f: f32) -> f32 {
    f * f
}

/// `Vector3::Normalize`, including its reciprocal square root.
fn normalize_vector(v: [f32; 3]) -> [f32; 3] {
    let len2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len2 != 0.0 {
        let oolen = inv_sqrt(len2);
        [v[0] * oolen, v[1] * oolen, v[2] * oolen]
    } else {
        v
    }
}

/// `Vector3::Normalize` as retail inlines it into
/// `NeutronMissileUpdate::doAttack` (`trueDir.Normalize()`, VA 0x6a424d):
/// that copy sums the squares as `z*z + y*y + x*x`, the reverse of the
/// out-of-line `Normalize` (0x42ea50) and of `Length2`'s source order, and
/// each partial sum rounds to 24 bits, so the length can differ by an ulp.
fn normalize_vector_inlined(v: [f32; 3]) -> [f32; 3] {
    let len2 = v[2] * v[2] + v[1] * v[1] + v[0] * v[0];
    if len2 != 0.0 {
        let oolen = inv_sqrt(len2);
        [v[0] * oolen, v[1] * oolen, v[2] * oolen]
    } else {
        v
    }
}

/// `Matrix3D::Set(const Vector3&, float)`: a rotation about a unit axis.
fn rotation_about_axis(axis: [f32; 3], angle: f32) -> Matrix3D {
    let (s, c) = (
        oxide_hour_core::fast_math::x87_sin(angle),
        oxide_hour_core::fast_math::x87_cos(angle),
    );
    let [x, y, z] = axis;
    Matrix3D([
        [
            x * x + c * (1.0 - x * x),
            x * y * (1.0 - c) - z * s,
            z * x * (1.0 - c) + y * s,
            0.0,
        ],
        [
            x * y * (1.0 - c) + z * s,
            y * y + c * (1.0 - y * y),
            y * z * (1.0 - c) - x * s,
            0.0,
        ],
        [
            z * x * (1.0 - c) - y * s,
            y * z * (1.0 - c) + x * s,
            z * z + c * (1.0 - z * z),
            0.0,
        ],
    ])
}

/// `Matrix3D::Rotate_X`: post-multiply the rotation by an X rotation.
///
/// `0x8b77e0` keeps `FSIN` and `FCOS` on the x87 stack, so each product
/// takes the extended sine and cosine.
fn rotate_x(m: &mut Matrix3D, theta: f32) {
    use oxide_hour_core::fast_math::x87_mul_ext as mul;
    let (s, c) = oxide_hour_core::fast_math::x87_sin_cos_ext(theta);
    for row in &mut m.0 {
        let (t1, t2) = (row[1], row[2]);
        row[1] = mul(t1, c) + mul(t2, s);
        row[2] = mul(t2, c) - mul(t1, s);
    }
}

/// `NeutronMissileUpdate::calcTransform`: aim at `pos`, turning no more
/// than `max_turn_rate` radians this frame, and build the object's transform
/// there.
fn calc_transform(list: &ObjectList, object: usize, pos: [f32; 3], max_turn_rate: f32) -> Matrix3D {
    let obj_pos = list.objects[object].position;
    let obj_dir = physics::x_vector(&list.objects[object]);
    let other_dir = normalize_vector([
        pos[0] - obj_pos[0],
        pos[1] - obj_pos[1],
        pos[2] - obj_pos[2],
    ]);

    let mut c = obj_dir[0] * other_dir[0] + obj_dir[1] * other_dir[1] + obj_dir[2] * other_dir[2];
    c = c.clamp(-1.0, 1.0);
    let mut angle = oxide_hour_core::fast_math::x87_acos(c);
    let new_dir = if angle.abs() < max_turn_rate {
        other_dir
    } else {
        angle = max_turn_rate;
        let cross = [
            obj_dir[1] * other_dir[2] - obj_dir[2] * other_dir[1],
            obj_dir[2] * other_dir[0] - obj_dir[0] * other_dir[2],
            obj_dir[0] * other_dir[1] - obj_dir[1] * other_dir[0],
        ];
        let axis = normalize_vector(cross);
        rotation_about_axis(axis, angle).rotate_vector(obj_dir)
    };
    build_transform_matrix(obj_pos, new_dir)
}

/// The launcher's physics velocity, as `projectileLaunchAtObjectOrPosition`
/// copies it.
fn launcher_velocity(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    launcher: Option<usize>,
) -> [f32; 3] {
    let Some(launcher) = launcher else {
        return [0.0; 3];
    };
    let Some(module) = physics_module(list, ctx, launcher) else {
        return [0.0; 3];
    };
    match &list.objects[launcher].modules[module].state {
        ModuleState::Physics(physics) => physics.vel,
        _ => unreachable!("a physics module"),
    }
}

/// `NeutronMissileUpdate::projectileLaunchAtObjectOrPosition` and
/// `projectileFireAtObjectOrPosition`: take the launcher's identity and
/// velocity, set the target and its point `TargetFromDirectlyAbove` above
/// it, and put the missile in its `LAUNCH` state. The launch transform is
/// the caller's resolved projectile-launch offset; with none, `doLaunch`
/// uses the launcher's object transform, the original's identity attach
/// offset.
#[allow(clippy::too_many_arguments)]
pub fn launch_neutron_missile(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    _object: usize,
    _module: usize,
    data: &NeutronMissileUpdateModuleData,
    launcher: Option<usize>,
    victim_pos: [f32; 3],
    launch_transform: Option<&Matrix3D>,
    state: &mut NeutronMissile,
) -> io::Result<()> {
    state.launcher = launcher.map_or(INVALID_ID, |launcher| list.objects[launcher].id);
    state.vel = launcher_velocity(list, ctx, launcher);
    state.launch_transform = launch_transform.copied();
    state.launch_attach = None;

    state.state = NeutronMissileState::Launch;
    state.state_timestamp = ctx.frame;

    state.target_pos = victim_pos;
    state.intermed_pos = state.target_pos;
    state.intermed_pos[2] += data.target_from_directly_above;
    Ok(())
}

/// `projectileLaunchAtObjectOrPosition` from a module's state: an object
/// victim is aimed at its position (bottom center), else the position is
/// the shot's. The launcher's slot and barrel are kept for `doLaunch` to
/// resolve, as retail does.
#[allow(clippy::too_many_arguments)]
pub(crate) fn launch_neutron(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &NeutronMissileUpdateModuleData,
    victim: Option<usize>,
    victim_pos: [f32; 3],
    launcher: usize,
    wslot: usize,
    barrel: usize,
) -> io::Result<()> {
    let target = victim.map_or(victim_pos, |v| list.objects[v].position);
    // The module's constructor always makes this state.
    let mut state = match &list.objects[object].modules[module].state {
        ModuleState::NeutronMissile(state) => state.as_ref().clone(),
        _ => unreachable!("a NeutronMissileUpdate module's state"),
    };
    let result = launch_neutron_missile(
        list,
        ctx,
        object,
        module,
        data,
        Some(launcher),
        target,
        None,
        &mut state,
    );
    if result.is_ok() {
        // Retail resolves the offset in `doLaunch`, with `TURRET_INVALID`.
        state.launch_attach = Some((wslot, barrel));
    }
    list.objects[object].modules[module].state = ModuleState::NeutronMissile(Box::new(state));
    result
}

/// `NeutronMissileUpdate::doLaunch`: the first update puts the missile at
/// its launch offset, turned on end, remembers the height and frame, and
/// arms it. A launcher that is gone destroys the missile.
fn do_launch(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &NeutronMissileUpdateModuleData,
    state: &mut NeutronMissile,
) -> io::Result<()> {
    if !state.is_launched {
        let Some(launcher) = list.find(state.launcher) else {
            state.launcher = INVALID_ID;
            destroy_object(list, ctx, object)?;
            return Ok(());
        };

        let mut world = if let Some(transform) = state.launch_transform {
            transform
        } else if let Some((wslot, barrel)) = state.launch_attach {
            crate::weapon::neutron_launch_position(list, ctx, launcher, wslot, barrel)?
        } else {
            crate::art::object_transform(list, launcher)
        };
        rotate_x(&mut world, FRAC_PI_2);
        let world_pos = world.translation();
        set_transform_matrix(list, ctx, object, &world)?;
        set_position(list, ctx, object, world_pos)?;

        list.objects[object].experience_sink = list.objects[launcher].id;
        state.is_launched = true;
        if data.target_from_directly_above != 0.0 {
            state.reached_intermediate_pos = false;
        }
        state.height_at_launch = list.objects[object].position[2];
        state.frame_at_launch = ctx.frame;
    }

    // Fall by the launcher's velocity.
    let mut pos = list.objects[object].position;
    for (p, v) in pos.iter_mut().zip(state.vel) {
        *p += v;
    }
    set_position(list, ctx, object, pos)?;

    state.state = NeutronMissileState::Attack;
    state.state_timestamp = ctx.frame;
    state.is_armed = true;
    Ok(())
}

/// `NeutronMissileUpdate::doAttack`: turn toward the intermediate point
/// until the target is reached, else toward the target; add the relative
/// speed less forward damping; and, during the special-speed time, put the
/// height on the original's accelerating curve and consume the jitter
/// draws. The straight-down slow factor is applied once the intermediate
/// point is reached.
fn do_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &NeutronMissileUpdateModuleData,
    state: &mut NeutronMissile,
) -> io::Result<()> {
    let mut speed = data.relative_speed;
    if data.target_from_directly_above != 0.0 && state.reached_intermediate_pos {
        speed *= STRAIGHT_DOWN_SLOW_FACTOR;
    }

    let mx = if state.no_turn_dist_left > 0.0 {
        crate::art::object_transform(list, object)
    } else {
        let target = if state.reached_intermediate_pos {
            state.target_pos
        } else {
            state.intermed_pos
        };
        calc_transform(list, object, target, data.max_turn_rate)
    };

    let true_dir = normalize_vector_inlined([mx.0[0][0], mx.0[1][0], mx.0[2][0]]);
    let damping = data.forward_damping;
    state.accel = [
        speed * true_dir[0] - damping * state.vel[0],
        speed * true_dir[1] - damping * state.vel[1],
        speed * true_dir[2] - damping * state.vel[2],
    ];
    for (v, a) in state.vel.iter_mut().zip(state.accel) {
        *v += a;
    }

    let mut pos = list.objects[object].position;
    let now = ctx.frame;
    if data.special_speed_time > 0
        && now <= state.frame_at_launch.wrapping_add(data.special_speed_time)
    {
        let elapsed = now.wrapping_sub(state.frame_at_launch);
        if elapsed < data.special_speed_time {
            let time_frac = elapsed as f32 / data.special_speed_time as f32;
            let mut accel_factor = data.special_accel_factor;
            if accel_factor < 0.01 {
                accel_factor = 0.01;
            }
            let mut new_pos = pos;
            new_pos[2] = state.height_at_launch
                + (sqr(accel_factor * time_frac) / accel_factor) * data.special_speed_height;

            state.vel = [
                new_pos[0] - pos[0],
                new_pos[1] - pos[1],
                new_pos[2] - pos[2],
            ];

            if data.special_jitter_distance > 0.0 {
                let amplitude = (1.0 - time_frac) * data.special_jitter_distance;
                let jitter = [
                    0.0,
                    ctx.random.real_f32(-1.0, 1.0) * amplitude,
                    ctx.random.real_f32(-1.0, 1.0) * amplitude,
                ];
                // The original rotates this offset by the missile's
                // transform and hands it to the drawable; the logic random
                // draws are what matter here.
                let _offset = mx.rotate_vector(jitter);
            }
        }
    }

    for (p, v) in pos.iter_mut().zip(state.vel) {
        *p += v;
    }
    set_transform_matrix(list, ctx, object, &mx)?;
    set_position(list, ctx, object, pos)?;
    Ok(())
}

/// `NeutronMissileUpdate::detonate`: kill (not destroy) the missile so its
/// die modules run, mark it dead, and hide its drawable.
fn detonate_neutron_missile(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    state: &mut NeutronMissile,
) -> io::Result<()> {
    crate::death::kill(list, ctx, object)?;
    state.state = NeutronMissileState::Dead;
    Ok(())
}

/// `NeutronMissileUpdate::projectileHandleCollision`: an unarmed warhead is
/// inert, the launcher is never hit, and anything else (including the
/// ground, `None`) detonates and stops colliding. It always claims the
/// collision.
pub fn neutron_missile_collision(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    _module: usize,
    state: &mut NeutronMissile,
    other: Option<usize>,
) -> io::Result<bool> {
    if !state.is_armed {
        return Ok(true);
    }
    if let Some(other) = other {
        if state.launcher == list.objects[other].id {
            return Ok(true);
        }
    }

    detonate_neutron_missile(list, ctx, object, state)?;
    list.objects[object].status |= OBJECT_STATUS_NO_COLLISIONS;
    Ok(true)
}

/// `projectileHandleCollision` from a module's state.
pub(crate) fn neutron_collision(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    other: Option<usize>,
) -> io::Result<bool> {
    // The module's constructor always makes this state.
    let mut state = match &list.objects[object].modules[module].state {
        ModuleState::NeutronMissile(state) => state.as_ref().clone(),
        _ => unreachable!("a NeutronMissileUpdate module's state"),
    };
    let result = neutron_missile_collision(list, ctx, object, module, &mut state, other);
    list.objects[object].modules[module].state = ModuleState::NeutronMissile(Box::new(state));
    result
}

/// `NeutronMissileUpdate::update`: snap to the intermediate point when
/// inside the bounding sphere and switch the velocity straight down at half
/// speed; then act on the current state, count the distance flown while
/// turning is forbidden, and collide with the ground below the terrain. It
/// must not sleep.
pub fn update_neutron_missile(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    _module: usize,
    data: &NeutronMissileUpdateModuleData,
    state: &mut NeutronMissile,
) -> io::Result<u32> {
    if !state.reached_intermediate_pos {
        let pos = list.objects[object].position;
        let delta = [
            state.intermed_pos[0] - pos[0],
            state.intermed_pos[1] - pos[1],
            state.intermed_pos[2] - pos[2],
        ];
        let dist_sqr = delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2];
        let bound = physics::bounding_sphere_radius(&list.objects[object].geometry);
        if dist_sqr <= bound * bound {
            state.reached_intermediate_pos = true;
            set_position(list, ctx, object, state.intermed_pos)?;
            // Summed (z² + x²) + y² (0x6a68c8-0x6a68e9).
            let vel = (state.vel[2] * state.vel[2]
                + state.vel[0] * state.vel[0]
                + state.vel[1] * state.vel[1])
                .sqrt();
            state.vel = [0.0, 0.0, -vel * STRAIGHT_DOWN_SLOW_FACTOR];
        }
    }

    let old_pos = list.objects[object].position;
    let old_pos_valid = state.state == NeutronMissileState::Attack;
    match state.state {
        NeutronMissileState::Prelaunch | NeutronMissileState::Dead => {}
        NeutronMissileState::Launch => do_launch(list, ctx, object, data, state)?,
        NeutronMissileState::Attack => do_attack(list, ctx, object, data, state)?,
    }

    if state.no_turn_dist_left > 0.0 && old_pos_valid {
        let new_pos = list.objects[object].position;
        let delta = [
            new_pos[0] - old_pos[0],
            new_pos[1] - old_pos[1],
            new_pos[2] - old_pos[2],
        ];
        // Summed (z² + y²) + x² (0x6a6981-0x6a6991).
        state.no_turn_dist_left -=
            (delta[2] * delta[2] + delta[1] * delta[1] + delta[0] * delta[0]).sqrt();
    }

    if state.state != NeutronMissileState::Prelaunch && state.state != NeutronMissileState::Dead {
        let pos = list.objects[object].position;
        // `Object::isAboveTerrain` measures against the object's own layer,
        // not bare ground: a missile over a bridge deck may be below the
        // deck while above the ground.
        let layer_height = crate::ai::clipped_layer_height(
            &list.bridges,
            &list.pathfinder,
            ctx,
            pos[0],
            pos[1],
            list.objects[object].layer,
        )?;
        if pos[2] - layer_height <= 0.0 && physics_module(list, ctx, object).is_some() {
            // A projectile's PhysicsBehavior hands the ground collision to
            // its ProjectileUpdateInterface.
            neutron_missile_collision(list, ctx, object, _module, state, None)?;
        }
    }

    Ok(UPDATE_SLEEP_NONE)
}

/// `NeutronMissileUpdate::update` from a module's state.
pub(crate) fn update_neutron(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &NeutronMissileUpdateModuleData,
) -> io::Result<u32> {
    // The module's constructor always makes this state.
    let mut state = match &list.objects[object].modules[module].state {
        ModuleState::NeutronMissile(state) => state.as_ref().clone(),
        _ => unreachable!("a NeutronMissileUpdate module's state"),
    };
    let result = update_neutron_missile(list, ctx, object, module, data, &mut state);
    list.objects[object].modules[module].state = ModuleState::NeutronMissile(Box::new(state));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_neutron_missile_normalizes_its_heading_z_first() {
        // 00-31-22's neutron missile 18303 at frame 42597: summing the
        // squares z first, as retail's inlined `trueDir.Normalize()` does,
        // lands each component an ulp below the x-first sum, which put its
        // position an ulp off retail's on the next frame.
        let v = [0x3F79_2450, 0xBE6B_2133, 0x3C3F_A0A1].map(f32::from_bits);
        let bits = |d: [f32; 3]| d.map(f32::to_bits);
        assert_eq!(
            bits(normalize_vector_inlined(v)),
            [0x3F79_244F, 0xBE6B_2132, 0x3C3F_A0A0]
        );
        assert_eq!(
            bits(normalize_vector(v)),
            [0x3F79_2450, 0xBE6B_2133, 0x3C3F_A0A1]
        );
    }
}
