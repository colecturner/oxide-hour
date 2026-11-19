//! `AIAttackPursueTargetState` and `AIAttackApproachTargetState`
//! (AIStates.cpp), a unit going after its victim or a fixed position, with
//! `AIUpdateInterface::requestAttackPath`, `computeAttackPath` and
//! `privateAttackPosition` (AIUpdate.cpp). A unit following its victim (a
//! guard's) is not ported, as nothing asks for it yet. A projectile's
//! approach makes its height precise while it lasts, and a computer's
//! hunting unit chases aircraft.

use super::attack::{
    attack, current_template, exit_attack, goal_pos_within_attack_range_to_position,
    is_attack_view_blocked_at, is_attack_view_blocked_at_position, is_contact_weapon, Step,
};
use super::locomotion::{current_locomotor_speed, forward_speed_of};
use super::mood::{self, attack_range, is_within_attack_range};
use super::moving::{
    compute_path, destroy_path, ending_move, exit_state_to_clear, internal_move_status,
    internal_on_enter_after_path, internal_on_enter_before_path, is_same_position, wake_up_now,
    MoveStatus, LOGICFRAMES_PER_SECOND, OBJECT_STATUS_IMMOBILE,
};
use super::{ai, ai_mut, OBJECT_STATUS_STEALTHED};
use crate::build_assistant::{find_position_around, ANY_Z_DELTA};
use crate::death::status_bit;
use crate::locomotor::{NO_SLOW_DOWN_AS_APPROACHING_DEST, PRECISE_Z_POS};
use crate::minefield::bounding_circle_radius;
use crate::module::{
    AiCommand, AiStateId, AttackStage, AttackState, CommandSource, LocomotorGoalType, MoveToState,
    FAST_AS_POSSIBLE,
};
use crate::object::{
    layer_for_destination, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use crate::partition::{
    boundary_distance_2d, boundary_distance_2d_to_position, boundary_distance_3d_from,
};
use crate::pathfind::destination::{
    adjust_destination, can_crush_or_squish, client_safe_quick_does_path_exist,
};
use crate::pathfind::search::{find_attack_path, find_attack_path_to_position, find_closest_path};
use crate::pathfind::{queue_for_path, update_goal, PATHFIND_CELL_SIZE_F};
use crate::physics::{is_doing_ground_movement, physics_module};
use crate::player::PlayerType;
use crate::terrain::ground_height;
use crate::upgrade::controlling_player;
use crate::weapon::{WeaponLock, NO_MAX_SHOTS_LIMIT};
use iron_dunes_data::thing::GEOMETRY_NAMES;
use iron_dunes_data::weapon::WeaponTemplate;
use std::io;

/// `MIN_RECOMPUTE_TIME`.
const MIN_RECOMPUTE_TIME: u32 = 10;

fn turret_for_current_weapon(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Option<usize> {
    super::attack::turret_for_current_weapon(list, ctx, object, module)
}

fn is_computer(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].player_type == PlayerType::Computer
}

fn is_human(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].player_type == PlayerType::Human
}

/// `AIUpdateInterface::getCurrentStateID() == AI_GUARD_RETALIATE`: the
/// pursue/approach states skip the human AI-command and computer-aircraft
/// bail-outs while retaliating (`reference/ea-AIStates.cpp:2969-2982,
/// 2607-2629`).
fn guard_retaliating(list: &ObjectList, object: usize, module: usize) -> bool {
    ai(list, object, module)
        .machine
        .as_ref()
        .is_some_and(|machine| matches!(&machine.state, AiStateId::Guard(state) if state.retaliate))
}

/// `Thing::isAboveTerrain`: the height above its layer is positive. A
/// degenerate bridge plane falls back to the ground, as
/// [`is_significantly_above_terrain`] does.
pub fn is_above_terrain(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let height = crate::ai::height_above_terrain(list, ctx, object).unwrap_or_else(|_| {
        let [x, y, z] = list.objects[object].position;
        z - ground_height(ctx.terrain, x, y)
    });
    height > 0.0
}

/// `Thing::isSignificantlyAboveTerrain`.
pub fn is_significantly_above_terrain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    // `Object::calculateHeightAboveTerrain` resolves the object's layer,
    // and `Thing` caches the result. A vertical bridge plane leaves
    // retail's intersection fraction uninitialized; the port's clipped
    // bridge height stops there, and this predicate falls back to the
    // ground in that degenerate case.
    let height = crate::ai::height_above_terrain(list, ctx, object).unwrap_or_else(|_| {
        let [x, y, z] = list.objects[object].position;
        z - ground_height(ctx.terrain, x, y)
    });
    height > -(3.0 * 3.0) * ctx.minefield.gravity
}

/// `Object::isMobile`.
fn is_mobile(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let o = &list.objects[object];
    !kind_of!(&ctx.things.templates[o.template], "IMMOBILE") && o.disabled_mask == 0
}

/// `AIUpdateInterface::setGoalPositionClipped`: a position from a player is
/// kept half a partition cell inside the map's extent; an aircraft
/// significantly above the terrain keeps at least its current locomotor's
/// preferred height from the edge instead. Any other source gives the
/// position as it is. (The move command has the same helper in
/// `ai::moving`, where `privateAttackPosition`'s call originally sits too.)
fn set_goal_position_clipped(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> [f32; 3] {
    let mut pos = pos;
    if source == CommandSource::Player {
        let mut fudge = list.partition.cell_size * 0.5;
        if kind_of!(
            &ctx.things.templates[list.objects[object].template],
            "AIRCRAFT"
        ) && is_significantly_above_terrain(list, ctx, object)
        {
            if let Some(current) = ai(list, object, module).current_locomotor {
                let preferred =
                    ai(list, object, module).locomotor_set.locomotors[current].preferred_height;
                fudge = fudge.max(preferred);
            }
        }
        let [hi_x, hi_y] =
            crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
        // The low corner is the origin; the original checks the low edge
        // before the high one, so the high edge wins where they cross.
        pos[0] = pos[0].max(fudge).min(hi_x - fudge);
        pos[1] = pos[1].max(fudge).min(hi_y - fudge);
    }
    pos
}

/// The object's and the victim's view from where the object stands, for one
/// moving on the ground at a victim not high above it.
fn view_blocked(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
) -> io::Result<bool> {
    if !is_doing_ground_movement(list, ctx, object, ai(list, object, module))?
        || is_significantly_above_terrain(list, ctx, victim)
    {
        return Ok(false);
    }
    let (at, to) = (list.objects[object].position, list.objects[victim].position);
    is_attack_view_blocked_at(list, ctx, object, at, victim, to)
}

/// `canPursue`: a victim with physics moving away, for a weapon on a turret,
/// fast enough to bother with and not to escape. A computer's crusher always
/// pursues what it can squish; one already too close does not.
fn can_pursue(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    weapon: &WeaponTemplate,
    victim: usize,
) -> bool {
    let Some(p) = physics_module(list, ctx, victim) else {
        return false;
    };
    if turret_for_current_weapon(list, ctx, object, module).is_none() {
        return false;
    }
    if ctx.ai_data.ai_crushes_infantry
        && is_computer(list, ctx, object)
        && can_crush_or_squish(list, ctx, object, victim)
    {
        return true;
    }
    if is_too_close(list, object, victim, weapon) {
        return false;
    }
    let ours = current_locomotor_speed(list, ctx, object, module);
    let speed = forward_speed_of(list, victim, p);
    // `ourMaxSpeed/10`: retail multiplies by `0.1f` (0x5cf125-0x5cf131).
    if speed >= ours || speed < ours * 0.1 {
        return false;
    }
    let (o, v) = (&list.objects[object], &list.objects[victim]);
    let (dx, dy) = (v.position[0] - o.position[0], v.position[1] - o.position[1]);
    let dir = crate::physics::unit_direction_2d(v);
    dx * dir[0] + dy * dir[1] >= 0.0
}

/// `Weapon::isTooClose`, 2D between bounding spheres.
fn is_too_close(list: &ObjectList, object: usize, victim: usize, weapon: &WeaponTemplate) -> bool {
    let minimum = (weapon.minimum_attack_range - PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
    if minimum == 0.0 {
        return false;
    }
    let (_, dist_sqr) = boundary_distance_2d(list, object, victim, f32::MAX);
    dist_sqr < minimum * minimum
}

/// `PartitionManager::getGoalDistanceSquared` with a target position: the
/// source's bounding circle at the goal against the point.
fn goal_distance_2d_to_position(
    list: &ObjectList,
    source: usize,
    goal: [f32; 3],
    target: [f32; 3],
) -> f32 {
    let (dx, dy) = (target[0] - goal[0], target[1] - goal[1]);
    let actual = dx * dx + dy * dy;
    let total = bounding_circle_radius(&list.objects[source].geometry);
    if total > 0.0 {
        let shrunken = actual.sqrt() - total;
        if shrunken <= 0.0 {
            0.0
        } else {
            shrunken * shrunken
        }
    } else {
        actual
    }
}

/// `Weapon::isGoalPosWithinAttackRange` of an object: its range from a place
/// the attacker may go, a quarter of a cell inside either limit. A bridge
/// is measured to the first of its attack points from which the goal is in
/// range, as the original tries the other only then.
pub fn is_goal_pos_within_attack_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    goal: [f32; 3],
    target: usize,
    weapon: &WeaponTemplate,
) -> io::Result<bool> {
    let quarter = PATHFIND_CELL_SIZE_F * 0.25;
    let bonus = crate::weapon::compute_bonus(list, ctx, source, weapon)?;
    let range = attack_range(weapon, &bonus) - quarter;
    let dist_sqr = if kind_of!(
        &ctx.things.templates[list.objects[target].template],
        "BRIDGE"
    ) {
        let (id, position) = (list.objects[target].id, list.objects[target].position);
        let points = crate::terrain::get_bridge_attack_points(&list.bridges, id, position);
        let mut dist_sqr = goal_distance_2d_to_position(list, source, goal, points[0]);
        if dist_sqr > range * range {
            dist_sqr = goal_distance_2d_to_position(list, source, goal, points[1]);
        }
        dist_sqr
    } else {
        crate::partition::boundary_distance_2d_at(list, source, goal, target)
    };
    // `getMinimumAttackRange()` is the raw minimum a quarter cell in; the
    // goal's oversize puts that quarter back: `max(raw, quarter)`.
    let minimum = (weapon.minimum_attack_range - quarter).max(0.0) + quarter;
    Ok(dist_sqr >= minimum * minimum && dist_sqr <= range * range)
}

/// `Weapon::getAttackDistance` of an object.
pub(crate) fn attack_distance(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    target: usize,
    weapon: &WeaponTemplate,
) -> io::Result<f32> {
    let bonus = crate::weapon::compute_bonus(list, ctx, source, weapon)?;
    Ok(attack_range(weapon, &bonus)
        + bounding_circle_radius(&list.objects[source].geometry)
        + bounding_circle_radius(&list.objects[target].geometry))
}

/// `StateMachine::getGoalPosition`.
fn machine_goal_position(list: &ObjectList, object: usize, module: usize) -> [f32; 3] {
    ai(list, object, module)
        .machine
        .as_ref()
        .map_or([0.0; 3], |m| m.goal_position)
}

/// `Weapon::isWithinAttackRange` from a position: the 2D distance between
/// the unit's and the position's bounds (the unit's bounding circle; the
/// position has none), between `getMinimumAttackRange` and `getAttackRange`.
fn is_within_attack_range_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    pos: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<bool> {
    let bonus = crate::weapon::compute_bonus(list, ctx, source, weapon)?;
    let dist_sqr = boundary_distance_2d_to_position(list, source, pos);
    let minimum = (weapon.minimum_attack_range - PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
    let range = attack_range(weapon, &bonus);
    Ok(dist_sqr >= minimum * minimum && dist_sqr <= range * range)
}

/// `Pathfinder::isAttackViewBlockedByObstacle` with no victim object: whether
/// the unit's view of `position` is blocked. The original only checks it for
/// a unit doing ground movement, from where it stands. The approach state
/// asks about its goal position (`m_goalPosition`, the machine's);
/// `computeAttackPath` about the position it was asked to attack
/// (`*victimPos`, `reference/community-AIUpdate.cpp:1851-1858`).
fn position_view_blocked(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    position: [f32; 3],
) -> io::Result<bool> {
    if !is_doing_ground_movement(list, ctx, object, ai(list, object, module))? {
        return Ok(false);
    }
    is_attack_view_blocked_at_position(list, ctx, object, list.objects[object].position, position)
}

/// The state's own `AIInternalMoveToState`.
fn move_state(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    stage: AttackStage,
) -> &mut MoveToState {
    let state = attack(list, object, module);
    match stage {
        AttackStage::Pursue => &mut state.pursue_move,
        _ => &mut state.approach_move,
    }
}

/// `AIInternalMoveToState::onEnter`, with the state's `computePath`: see
/// [`super::moving::internal_on_enter`].
fn internal_enter(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    stage: AttackStage,
) -> io::Result<Step> {
    let waiting = ai(list, object, module).waiting_for_path;
    let immobile = list.objects[object].status & OBJECT_STATUS_IMMOBILE != 0;
    let m = move_state(list, object, module, stage);
    m.waiting_for_path = waiting;
    if immobile {
        return Ok(Step::Failure);
    }
    m.try_one_more_repath = true;
    let mut state = m.clone();
    internal_on_enter_before_path(list, ctx, object, module, &mut state)?;
    *move_state(list, object, module, stage) = state;
    if !compute_path_of_stage(list, ctx, object, module, stage)? {
        ending_move(ai_mut(list, object, module));
        return Ok(Step::Failure);
    }
    internal_on_enter_after_path(list, ctx, object, module);
    Ok(Step::Continue)
}

/// The current state's `computePath`, called by the internal move's update.
pub(super) fn compute_path_of_current_stage(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let stage = attack(list, object, module).stage;
    compute_path_of_stage(list, ctx, object, module, stage)
}

fn compute_path_of_stage(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    stage: AttackStage,
) -> io::Result<bool> {
    match stage {
        AttackStage::Pursue => compute_pursue_path(list, ctx, object, module),
        _ => compute_approach_path(list, ctx, object, module),
    }
}

/// `AIAttackPursueTargetState::computePath`: a stuck unit stops pursuing. A
/// path that has not gone is kept for a while, and while the victim stays
/// about where it was. A victim that can be pursued is pathed straight to.
fn compute_pursue_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    if !is_mobile(list, ctx, object) {
        return Ok(false);
    }
    let state = ai(list, object, module);
    if state.is_blocked_and_stuck {
        return Ok(false);
    }
    let force = state.path.is_none() && !state.waiting_for_path;
    if move_state(list, object, module, AttackStage::Pursue).waiting_for_path {
        return Ok(true);
    }
    let now = ctx.frame;
    let a = attack(list, object, module);
    if !force && now.wrapping_sub(a.approach_timestamp) < MIN_RECOMPUTE_TIME {
        return Ok(true);
    }
    a.approach_timestamp = now;
    let (goal, prev) = (a.goal, a.prev_victim_pos);
    let Some(victim) = list.find(goal) else {
        return Ok(false);
    };
    let (ours, theirs) = (list.objects[object].position, list.objects[victim].position);
    if !force && is_same_position(ours, prev, theirs) {
        return Ok(true);
    }
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(false);
    };
    if !can_pursue(list, ctx, object, module, weapon, victim) {
        return Ok(false);
    }
    let a = attack(list, object, module);
    a.prev_victim_pos = theirs;
    a.stop_if_in_range = false;
    let m = &mut a.pursue_move;
    m.adjusts_destination = true;
    m.goal_position = theirs;
    m.waiting_for_path = true;
    super::moving::request_path(list, ctx, object, module, theirs, false)?;
    Ok(true)
}

/// `AIAttackPursueTargetState::onEnter`: success goes on to approach. Only a
/// weapon on a turret pursues, and the turret aims as it goes; a player's unit
/// does not after what it picked out itself.
pub(super) fn enter_pursue(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "PROJECTILE") {
        return Ok(Step::Success);
    }
    let goal = attack(list, object, module).goal;
    let Some(victim) = list.find(goal) else {
        return Ok(Step::Success);
    };
    attack(list, object, module).pursue_move.adjusts_destination = false;
    if is_human(list, ctx, object)
        && ai(list, object, module).last_command_source == crate::module::CommandSource::Ai
        && !guard_retaliating(list, object, module)
    {
        return Ok(Step::Success);
    }
    let a = attack(list, object, module);
    a.prev_victim_pos = [0.0; 3];
    a.approach_timestamp = 0u32.wrapping_sub(MIN_RECOMPUTE_TIME);
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(Step::Failure);
    };
    let id = list.objects[object].id;
    if !can_pursue(list, ctx, object, module, weapon, victim) {
        crate::trace_obj!(ctx.frame, id, "pursue enter: cannot pursue");
        return Ok(Step::Success);
    }
    let Some(slot) = turret_for_current_weapon(list, ctx, object, module) else {
        crate::trace_obj!(ctx.frame, id, "pursue enter: no turret");
        return Ok(Step::Success);
    };
    super::attack::set_attack_turret_target(list, ctx, object, module, slot, Some(victim));
    if !compute_pursue_path(list, ctx, object, module)? {
        crate::trace_obj!(ctx.frame, id, "pursue enter: no path");
        return Ok(Step::Success);
    }
    internal_enter(list, ctx, object, module, AttackStage::Pursue)
}

/// A victim stealthed from the unit, which it cannot go after.
fn is_hidden(list: &ObjectList, victim: usize) -> bool {
    let v = &list.objects[victim];
    v.status & OBJECT_STATUS_STEALTHED != 0
        && v.status & status_bit!("DETECTED") == 0
        && v.status & status_bit!("DISGUISED") == 0
}

/// `AIAttackPursueTargetState::update`: on its victim's heels, in range and in
/// view, it matches the victim's speed, or a little less if the place it is
/// going is in range, or runs over what it can crush. Otherwise as fast as
/// possible. On the first pursuit, its turret takes what it passes.
pub(super) fn update_pursue(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let code = pursue_update_internal(list, ctx, object, module)?;
    if attack(list, object, module).initial_pursue {
        look_for_temporary_target(list, ctx, object, module)?;
    }
    Ok(code)
}

fn look_for_temporary_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if let Some(slot) = turret_for_current_weapon(list, ctx, object, module) {
        if let Some(target) = mood::next_mood_target(list, ctx, object, module, true, false)? {
            super::attack::set_attack_turret_target(list, ctx, object, module, slot, Some(target));
        }
    }
    Ok(())
}

fn pursue_update_internal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let goal = attack(list, object, module).goal;
    let Some(victim) = list.find(goal) else {
        super::jet::notify_victim_is_dead(list, ctx, object, module);
        ai_mut(list, object, module).current_victim = INVALID_ID;
        return Ok(Step::Failure);
    };
    attack(list, object, module).stop_if_in_range = false;
    if is_hidden(list, victim) {
        return Ok(Step::Failure);
    }
    ai_mut(list, object, module).current_victim = goal;
    if !compute_pursue_path(list, ctx, object, module)? {
        return Ok(Step::Failure);
    }
    if internal_move_status(list, ctx, object, module)? != MoveStatus::Continue {
        return Ok(Step::Success);
    }
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(Step::Failure);
    };
    let Some(slot) = turret_for_current_weapon(list, ctx, object, module) else {
        return Ok(Step::Success);
    };
    let physics = physics_module(list, ctx, victim);
    let blocked = view_blocked(list, ctx, object, module, victim)?;
    let in_range = is_within_attack_range(list, ctx, object, victim, weapon)?;
    let desired = match physics {
        Some(p) if !blocked && in_range => {
            super::attack::set_attack_turret_target(list, ctx, object, module, slot, Some(victim));
            attack(list, object, module).initial_pursue = false;
            let mut speed = forward_speed_of(list, victim, p);
            let at = list.objects[object].position;
            if is_goal_pos_within_attack_range(list, ctx, object, at, victim, weapon)? {
                speed *= 0.95;
            }
            if can_crush_or_squish(list, ctx, object, victim) {
                speed = FAST_AS_POSSIBLE;
            }
            speed
        }
        _ => FAST_AS_POSSIBLE,
    };
    ai_mut(list, object, module).desired_speed = desired;
    Ok(Step::Continue)
}

/// `AIAttackPursueTargetState::onExit`.
pub(super) fn exit_pursue(list: &mut ObjectList, object: usize, module: usize) {
    ending_move(ai_mut(list, object, module));
    attack(list, object, module).initial_pursue = false;
}

/// `AIAttackApproachTargetState::computePath`: a stuck unit paths again. A
/// path that has not gone is kept for a while, and while the victim stays
/// about where it was. One that can be pursued goes back to pursuing. Then an
/// attack path from a place to shoot from; a contact weapon runs into its
/// victim, not slowing down. With no goal object the attack is on the
/// machine's goal position, which does not move; only a forced repath asks
/// for a new attack path there.
fn compute_approach_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    if !is_mobile(list, ctx, object) {
        return Ok(false);
    }
    let state = ai(list, object, module);
    let mut force = state.is_blocked_and_stuck;
    if attack(list, object, module).approach_move.waiting_for_path {
        return Ok(true);
    }
    let state = ai(list, object, module);
    if !force && state.path.is_none() && !state.waiting_for_path {
        force = true;
    }
    let now = ctx.frame;
    let a = attack(list, object, module);
    if !force && now.wrapping_sub(a.approach_timestamp) < MIN_RECOMPUTE_TIME {
        return Ok(true);
    }
    a.approach_timestamp = now;
    let (goal, prev) = (a.goal, a.prev_victim_pos);
    if goal == INVALID_ID {
        // A fixed position: setAdjustsDestination(TRUE), m_stopIfInRange
        // FALSE (missiles hit the position), and the machine's goal as the
        // move's goal. A fixed position does not move, so only a forced
        // repath asks the pathfinder for a new attack path.
        let position = machine_goal_position(list, object, module);
        let a = attack(list, object, module);
        a.approach_move.adjusts_destination = true;
        a.stop_if_in_range = false;
        a.approach_move.goal_position = position;
        if !force {
            return Ok(true);
        }
        a.approach_move.waiting_for_path = true;
        request_attack_path(list, ctx, object, module, INVALID_ID, position);
        return Ok(true);
    }
    let Some(victim) = list.find(goal) else {
        // `isGoalObjectDestroyed`, which the approach state answers as a
        // success; the update that clears the victim handles it first.
        return Ok(false);
    };
    let (ours, theirs) = (list.objects[object].position, list.objects[victim].position);
    if !force && is_same_position(ours, prev, theirs) {
        return Ok(true);
    }
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(false);
    };
    attack(list, object, module).prev_victim_pos = theirs;
    if can_pursue(list, ctx, object, module, weapon, victim) {
        return Ok(false);
    }
    let contact = is_contact_weapon(weapon);
    let id = list.objects[victim].id;
    if contact {
        let state = ai_mut(list, object, module);
        state.ignore_obstacle = id;
        state.path_extra_distance = 10.0 * PATHFIND_CELL_SIZE_F;
    }
    let a = attack(list, object, module);
    a.approach_move.adjusts_destination = !contact;
    a.approach_move.goal_position = theirs;
    a.approach_move.waiting_for_path = true;
    a.stop_if_in_range = false;
    let v = &list.objects[victim];
    let above = if GEOMETRY_NAMES[v.geometry.geometry_type] == "SPHERE" {
        0.0
    } else {
        v.geometry.height * 0.5
    };
    let center = [theirs[0], theirs[1], theirs[2] + above];
    request_attack_path(list, ctx, object, module, id, center);
    Ok(true)
}

/// `AIUpdateInterface::requestAttackPath`: asking again within three frames
/// waits two seconds, with no locomotor goal.
fn request_attack_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: crate::object::ObjectId,
    position: [f32; 3],
) {
    let state = ai_mut(list, object, module);
    state.requested_destination = position;
    state.requested_victim = victim;
    state.is_attack_path = true;
    state.is_approach_path = false;
    state.is_safe_path = false;
    state.waiting_for_path = true;
    if state.path_timestamp > ctx.frame.wrapping_sub(3) {
        state.queue_for_path_frame = ctx.frame + 2 * LOGICFRAMES_PER_SECOND;
        state.locomotor_goal = LocomotorGoalType::None;
        return;
    }
    let id = list.objects[object].id;
    queue_for_path(list, id);
}

/// `AIUpdateInterface::getCurLocomotor` and `Locomotor::setUsePreciseZPos`:
/// a projectile entering the approach keeps its own height, and leaving it
/// gives the height back to the locomotor.
fn set_precise_z(list: &mut ObjectList, object: usize, module: usize, precise: bool) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        if precise {
            state.locomotor_set.locomotors[current].flags |= PRECISE_Z_POS;
        } else {
            state.locomotor_set.locomotors[current].flags &= !PRECISE_Z_POS;
        }
    }
}

/// `AIUpdateInterface::getCurrentStateID() == AI_HUNT`: `AI_ATTACK_AREA` and
/// `AI_ATTACK_SQUAD` share the state but are not hunts here.
fn is_hunting(list: &ObjectList, object: usize, module: usize) -> bool {
    matches!(
        ai(list, object, module).machine.as_ref().map(|m| &m.state),
        Some(AiStateId::Hunt(state)) if !state.is_area && state.squad.is_none()
    )
}

/// `AIAttackApproachTargetState::onEnter`: a victim in range and in view is
/// reached already. A player's unit does not go after what it picked out
/// itself, unless to run into it; a computer's unit does not chase aircraft
/// unless it is hunting. One that can be pursued goes to the aim that sends
/// it pursuing. Its turret aims as it goes. The state's destination is
/// adjusted once the path is found, not as it starts. With no goal object,
/// the fixed position's path goes first, and no victim checks apply. A
/// projectile's approach makes its height precise.
pub(super) fn enter_approach(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "PROJECTILE") {
        set_precise_z(list, object, module, true);
    }
    let goal = attack(list, object, module).goal;
    let a = attack(list, object, module);
    a.prev_victim_pos = [0.0; 3];
    a.approach_timestamp = 0u32.wrapping_sub(MIN_RECOMPUTE_TIME);
    if goal == INVALID_ID {
        // For a variety of reasons, an existing path must go or the state
        // spins.
        destroy_path(list, object, module);
        // Attacking a position: a turret whose current weapon is on it aims
        // at the position as the unit goes.
        if let Some(slot) = turret_for_current_weapon(list, ctx, object, module) {
            super::attack::set_turret_target_position(list, ctx, object, module, slot);
        }
        if !compute_approach_path(list, ctx, object, module)? {
            return Ok(Step::Failure);
        }
        attack(list, object, module)
            .approach_move
            .adjusts_destination = false;
        let step = internal_enter(list, ctx, object, module, AttackStage::Approach)?;
        attack(list, object, module)
            .approach_move
            .adjusts_destination = true;
        return Ok(step);
    }
    let Some(victim) = list.find(goal) else {
        return Ok(Step::Success);
    };
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(Step::Failure);
    };
    if is_within_attack_range(list, ctx, object, victim, weapon)?
        && !view_blocked(list, ctx, object, module, victim)?
    {
        return Ok(Step::Success);
    }
    if !guard_retaliating(list, object, module) {
        if is_human(list, ctx, object) {
            let state = ai(list, object, module);
            if state.last_command_source == crate::module::CommandSource::Ai
                && !state.allowed_to_chase
                && !is_contact_weapon(weapon)
            {
                return Ok(Step::Failure);
            }
        } else if chases_no_aircraft(list, ctx, object, module, victim) {
            return Ok(Step::Failure);
        }
    }
    if can_pursue(list, ctx, object, module, weapon, victim) {
        return Ok(Step::Success);
    }
    if let Some(slot) = turret_for_current_weapon(list, ctx, object, module) {
        super::attack::set_attack_turret_target(list, ctx, object, module, slot, Some(victim));
    }
    if !compute_approach_path(list, ctx, object, module)? {
        return Ok(Step::Failure);
    }
    attack(list, object, module)
        .approach_move
        .adjusts_destination = false;
    let step = internal_enter(list, ctx, object, module, AttackStage::Approach)?;
    attack(list, object, module)
        .approach_move
        .adjusts_destination = true;
    Ok(step)
}

/// A computer's unit leaves an airborne aircraft alone unless it is hunting
/// (`AI_HUNT`; `AI_ATTACK_AREA` and `AI_ATTACK_SQUAD` are not hunts here).
fn chases_no_aircraft(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
) -> bool {
    let v = &list.objects[victim];
    kind_of!(&ctx.things.templates[v.template], "AIRCRAFT")
        && v.status & super::OBJECT_STATUS_AIRBORNE_TARGET != 0
        && !is_hunting(list, object, module)
}

/// `AIAttackApproachTargetState::update`: a unit on no attack path stops as
/// soon as it can fire. Arriving, or giving up, always succeeds, for it may
/// aim and approach again. On the first approach, its turret takes what it
/// passes.
pub(super) fn update_approach(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let mut code = approach_update_internal(list, ctx, object, module)?;
    // `m_follow && m_isAttackingObject` (`ea-AIStates.cpp:2759-2774`): while
    // both are alive and can move, the approach goes on, in case the victim
    // moves; an ending only stops it being the initial approach.
    let goal = attack(list, object, module).goal;
    if attack(list, object, module).follow && goal != INVALID_ID {
        if let Some(victim) = list.find(goal) {
            let mobile = is_mobile(list, ctx, object);
            let immobile_victim = kind_of!(
                &ctx.things.templates[list.objects[victim].template],
                "IMMOBILE"
            );
            if mobile && !immobile_victim {
                if code != Step::Continue {
                    attack(list, object, module).initial_approach = false;
                }
                code = Step::Continue;
            }
        }
    }
    if attack(list, object, module).initial_approach {
        look_for_temporary_target(list, ctx, object, module)?;
    }
    Ok(code)
}

fn approach_update_internal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let goal = attack(list, object, module).goal;
    if goal == INVALID_ID {
        // Attacking a fixed position: no victim to set, and the state stops
        // as soon as it can fire from where it is.
        let stop_if_in_range = !ai(list, object, module).is_attack_path;
        attack(list, object, module).stop_if_in_range = stop_if_in_range;
        let position = machine_goal_position(list, object, module);
        if stop_if_in_range {
            if let Some(weapon) = current_template(list, ctx, object) {
                if is_within_attack_range_at(list, ctx, object, position, weapon)?
                    && !position_view_blocked(list, ctx, object, module, position)?
                {
                    return Ok(Step::Success);
                }
            }
        }
        if !compute_approach_path(list, ctx, object, module)? {
            return Ok(Step::Failure);
        }
        return match internal_move_status(list, ctx, object, module)? {
            MoveStatus::Continue => Ok(Step::Continue),
            MoveStatus::Arrived => Ok(Step::Success),
            MoveStatus::Failed => Ok(Step::Failure),
        };
    }
    let Some(victim) = list.find(goal) else {
        super::jet::notify_victim_is_dead(list, ctx, object, module);
        ai_mut(list, object, module).current_victim = INVALID_ID;
        return Ok(Step::Failure);
    };
    let stop_if_in_range = !ai(list, object, module).is_attack_path;
    attack(list, object, module).stop_if_in_range = stop_if_in_range;
    if is_computer(list, ctx, object) && chases_no_aircraft(list, ctx, object, module, victim) {
        return Ok(Step::Failure);
    }
    if is_hidden(list, victim) {
        return Ok(Step::Failure);
    }
    ai_mut(list, object, module).current_victim = goal;
    let weapon = current_template(list, ctx, object);
    if let Some(weapon) = weapon {
        let in_range = is_within_attack_range(list, ctx, object, victim, weapon)?;
        if is_contact_weapon(weapon) && in_range {
            return Ok(Step::Success);
        }
        if stop_if_in_range && in_range && !view_blocked(list, ctx, object, module, victim)? {
            return Ok(Step::Success);
        }
    }
    if !compute_approach_path(list, ctx, object, module)? {
        return Ok(Step::Success);
    }
    match internal_move_status(list, ctx, object, module)? {
        MoveStatus::Continue => Ok(Step::Continue),
        _ => Ok(Step::Success),
    }
}

/// `AIAttackApproachTargetState::onExit`: the move ends, a projectile gives
/// its height back to the locomotor, and a unit on the ground very near its
/// goal goes exactly there.
pub(super) fn exit_approach(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let projectile = kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "PROJECTILE"
    );
    let state = ai_mut(list, object, module);
    ending_move(state);
    state.ignore_obstacle = INVALID_ID;
    if projectile {
        set_precise_z(list, object, module, false);
    }
    if is_doing_ground_movement(list, ctx, object, ai(list, object, module))? {
        let goal = attack(list, object, module).approach_move.goal_position;
        let at = list.objects[object].position;
        let (dx, dy) = (goal[0] - at[0], goal[1] - at[1]);
        if dx * dx + dy * dy < PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F * 0.125 {
            set_position(list, ctx, object, goal)?;
        }
    }
    attack(list, object, module).initial_approach = false;
    Ok(())
}

/// `Weapon::computeApproachTarget` for a victim, with no angle offset:
/// along the line from the victim to the unit (between their bounding
/// circles), nine tenths of the weapon's range from the victim, at the
/// victim's height; the unit's own place if it is right there. An
/// aircraft that adjusts its destination then finds a free cell in range
/// near it. Within the weapon's minimum range, it backs off instead.
fn compute_approach_target(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
    weapon: &WeaponTemplate,
) -> io::Result<[f32; 3]> {
    let (s, v) = (&list.objects[object], &list.objects[victim]);
    // getVectorTo(victim, unit), FROM_BOUNDINGSPHERE_2D.
    let mut dir = [s.position[0] - v.position[0], s.position[1] - v.position[1]];
    let actual = dir[0] * dir[0] + dir[1] * dir[1];
    let total = bounding_circle_radius(&v.geometry) + bounding_circle_radius(&s.geometry);
    if total > 0.0 {
        let actual = actual.sqrt();
        let shrunken = actual - total;
        let shrink = if shrunken <= 0.0 {
            0.0
        } else {
            shrunken / actual
        };
        dir = [dir[0] * shrink, dir[1] * shrink];
    }
    let dist = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
    let minimum = (weapon.minimum_attack_range - PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
    if minimum > PATHFIND_CELL_SIZE_F && dist < minimum {
        // Too close: out from the victim, halfway between the ranges (and
        // both bounding circles) away. Aloft, it goes on ahead rather
        // than turning back, then stays on the map.
        let mut dir = [s.position[0] - v.position[0], s.position[1] - v.position[1]];
        let length = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
        if length != 0.0 {
            dir = [dir[0] / length, dir[1] / length];
        }
        let [x, y, z] = s.position;
        if z - crate::ai::clipped_layer_height(&list.bridges, &list.pathfinder, ctx, x, y, s.layer)?
            > 0.0
        {
            let angle = iron_dunes_core::fast_math::x87_atan2(-dir[1], -dir[0]);
            let mut rel = s.orientation - angle;
            let two_pi = 2.0 * std::f32::consts::PI;
            if rel > two_pi {
                rel -= two_pi;
            }
            if rel < -two_pi {
                rel += two_pi;
            }
            if rel.abs() < std::f32::consts::PI / 2.0 {
                dir = [-dir[0], -dir[1]];
            }
        }
        let bonus = crate::weapon::compute_bonus(list, ctx, object, weapon)?;
        let range = (attack_range(weapon, &bonus) + minimum) / 2.0
            + bounding_circle_radius(&v.geometry)
            + bounding_circle_radius(&s.geometry);
        let mut approach = [
            range * dir[0] + v.position[0],
            range * dir[1] + v.position[1],
            v.position[2],
        ];
        // clipToTerrainExtent.
        let hi = crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
        for axis in 0..2 {
            approach[axis] = approach[axis]
                .max(PATHFIND_CELL_SIZE_F)
                .min(hi[axis] - PATHFIND_CELL_SIZE_F);
        }
        return Ok(approach);
    }
    if dist < 0.001 {
        return Ok(s.position);
    }
    if is_contact_weapon(weapon) {
        return Ok(v.position);
    }
    let dir = [dir[0] / dist, dir[1] / dist];
    let bonus = crate::weapon::compute_bonus(list, ctx, object, weapon)?;
    let range = attack_range(weapon, &bonus) * 0.9;
    let mut approach = [
        range * dir[0] + v.position[0],
        range * dir[1] + v.position[1],
        v.position[2],
    ];
    if crate::pathfind::destination::is_aircraft_that_adjusts_destination(
        ctx,
        ai(list, object, module),
    ) {
        adjust_target_destination(list, ctx, object, victim, weapon, &mut approach)?;
    }
    Ok(approach)
}

/// `Weapon::computeApproachTarget` with no victim object: the vector from
/// the position to the unit (`FROM_BOUNDINGSPHERE_2D`, shrunk by the unit's
/// own circle only), nine tenths of the weapon's range from the position, at
/// its height; the unit's own place if it is right there. An aircraft that
/// adjusts its destination then finds a free cell in range near it. Within
/// the weapon's minimum range, it backs off instead.
fn compute_approach_target_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<[f32; 3]> {
    let s = &list.objects[object];
    // `getVectorTo(source, pos)`: pos - source, shrunk by the source's
    // bounding circle, then flipped to point from the position to the unit.
    let mut dir = [s.position[0] - pos[0], s.position[1] - pos[1], 0.0];
    let actual = dir[0] * dir[0] + dir[1] * dir[1];
    let total = bounding_circle_radius(&s.geometry);
    if total > 0.0 {
        let actual = actual.sqrt();
        let shrunken = actual - total;
        let shrink = if shrunken <= 0.0 {
            0.0
        } else {
            shrunken / actual
        };
        dir = [dir[0] * shrink, dir[1] * shrink, 0.0];
    }
    let dist = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
    let minimum = (weapon.minimum_attack_range - PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
    if minimum > PATHFIND_CELL_SIZE_F && dist < minimum {
        // Too close: out from the position, halfway between the ranges (and
        // the unit's bounding circle) away. Aloft, it goes on ahead rather
        // than turning back, then stays on the map.
        let mut dir = [s.position[0] - pos[0], s.position[1] - pos[1]];
        let length = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
        if length != 0.0 {
            dir = [dir[0] / length, dir[1] / length];
        }
        let [x, y, z] = s.position;
        if z - crate::ai::clipped_layer_height(&list.bridges, &list.pathfinder, ctx, x, y, s.layer)?
            > 0.0
        {
            let angle = iron_dunes_core::fast_math::x87_atan2(-dir[1], -dir[0]);
            let mut rel = s.orientation - angle;
            let two_pi = 2.0 * std::f32::consts::PI;
            if rel > two_pi {
                rel -= two_pi;
            }
            if rel < -two_pi {
                rel += two_pi;
            }
            if rel.abs() < std::f32::consts::PI / 2.0 {
                dir = [-dir[0], -dir[1]];
            }
        }
        let bonus = crate::weapon::compute_bonus(list, ctx, object, weapon)?;
        let range =
            (attack_range(weapon, &bonus) + minimum) / 2.0 + bounding_circle_radius(&s.geometry);
        let mut approach = [range * dir[0] + pos[0], range * dir[1] + pos[1], pos[2]];
        // clipToTerrainExtent.
        let hi = crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
        for axis in 0..2 {
            approach[axis] = approach[axis]
                .max(PATHFIND_CELL_SIZE_F)
                .min(hi[axis] - PATHFIND_CELL_SIZE_F);
        }
        return Ok(approach);
    }
    if dist < 0.001 {
        return Ok(s.position);
    }
    if is_contact_weapon(weapon) {
        return Ok(pos);
    }
    let dir = [dir[0] / dist, dir[1] / dist];
    let bonus = crate::weapon::compute_bonus(list, ctx, object, weapon)?;
    let range = attack_range(weapon, &bonus) * 0.9;
    let mut approach = [range * dir[0] + pos[0], range * dir[1] + pos[1], pos[2]];
    if crate::pathfind::destination::is_aircraft_that_adjusts_destination(
        ctx,
        ai(list, object, module),
    ) {
        // The original passes `pos` and the output as the same object, so
        // the range check inside the search uses the unadjusted approach
        // target as the position to attack.
        adjust_target_destination_to_position(list, ctx, object, weapon, &mut approach)?;
    }
    Ok(approach)
}

/// `Pathfinder::adjustTargetDestination`: from the cell of the place (its
/// corner for a unit that sits on corners), spiralling out over at most
/// 400 more, the first ground cell the unit could take as its goal whose
/// place is within range of the victim (`checkForTarget`). Nothing off the
/// map.
fn adjust_target_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    victim: usize,
    weapon: &WeaponTemplate,
    dest: &mut [f32; 3],
) -> io::Result<bool> {
    use crate::pathfind::destination::{adjust_coord_to_cell, check_destination, world_to_cell};
    let (radius, center) = crate::pathfind::radius_and_center(&list.objects[object].geometry);
    let mut at = *dest;
    if !center {
        at[0] += PATHFIND_CELL_SIZE_F / 2.0;
        at[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let (cell, outside) = world_to_cell(list, at);
    if outside {
        return Ok(false);
    }
    let ground = crate::object::LAYER_GROUND;
    let check = |cell: [i32; 2], dest: &mut [f32; 3]| -> io::Result<bool> {
        if check_destination(list, ctx, object, cell, ground, radius, center)? {
            let pos = adjust_coord_to_cell(list, ctx, cell, center, ground)?;
            if is_goal_pos_within_attack_range(list, ctx, object, pos, victim, weapon)? {
                *dest = pos;
                return Ok(true);
            }
        }
        Ok(false)
    };
    let [mut i, mut j] = cell;
    if check([i, j], dest)? {
        return Ok(true);
    }
    let mut limit = 400;
    let mut delta = 1;
    while limit > 0 {
        for (di, dj, grow) in [(1, 0, false), (0, 1, true), (-1, 0, false), (0, -1, true)] {
            for _ in 0..delta {
                i += di;
                j += dj;
                limit -= 1;
                if check([i, j], dest)? {
                    return Ok(true);
                }
            }
            if grow {
                delta += 1;
            }
        }
    }
    Ok(false)
}

/// [`adjust_target_destination`] with a target position instead of a victim.
/// The original passes the same object as `pos` and the output, so the range
/// check uses the unadjusted approach target as the point being attacked.
fn adjust_target_destination_to_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    weapon: &WeaponTemplate,
    dest: &mut [f32; 3],
) -> io::Result<bool> {
    use crate::pathfind::destination::{adjust_coord_to_cell, check_destination, world_to_cell};
    let (radius, center) = crate::pathfind::radius_and_center(&list.objects[object].geometry);
    let mut at = *dest;
    if !center {
        at[0] += PATHFIND_CELL_SIZE_F / 2.0;
        at[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let (cell, outside) = world_to_cell(list, at);
    if outside {
        return Ok(false);
    }
    let target = *dest;
    let ground = crate::object::LAYER_GROUND;
    let check = |cell: [i32; 2], dest: &mut [f32; 3]| -> io::Result<bool> {
        if check_destination(list, ctx, object, cell, ground, radius, center)? {
            let pos = adjust_coord_to_cell(list, ctx, cell, center, ground)?;
            if goal_pos_within_attack_range_to_position(list, ctx, object, pos, target, weapon)? {
                *dest = pos;
                return Ok(true);
            }
        }
        Ok(false)
    };
    let [mut i, mut j] = cell;
    if check([i, j], dest)? {
        return Ok(true);
    }
    let mut limit = 400;
    let mut delta = 1;
    while limit > 0 {
        for (di, dj, grow) in [(1, 0, false), (0, 1, true), (-1, 0, false), (0, -1, true)] {
            for _ in 0..delta {
                i += di;
                j += dj;
                limit -= 1;
                if check([i, j], dest)? {
                    return Ok(true);
                }
            }
            if grow {
                delta += 1;
            }
        }
    }
    Ok(false)
}

/// `goal.length()` in `computeAttackPath` (`reference/ea-AIUpdate.cpp:1987`)
/// as retail inlines it (VA 0x5aa9bb-0x5aa9cf): `x*x + z*z`, then `y*y`,
/// each partial sum rounded to 24 bits.
fn goal_offset_length(d: [f32; 3]) -> f32 {
    ((d[0] * d[0] + d[2] * d[2]) + d[1] * d[1]).sqrt()
}

/// `AIUpdateInterface::computeAttackPath` from the pathfinder's queue: whether
/// it is settled, with a path or in range without one. An aircraft in the
/// air heads straight for a place in range of its victim
/// ([`compute_approach_target`]). A contact weapon goes right to
/// the victim, unless that is hardly a step. Otherwise the pathfinder finds a
/// place to attack from; without a victim it uses the position form
/// ([`find_attack_path_to_position`]), and one short of that, near the unit,
/// unstacks it. A requested victim that no longer resolves is no victim:
/// `doPathfind` passes `&m_requestedDestination`, so the search heads for
/// that position (`reference/ea-AIUpdate.cpp:441-446, 1815-1819, 1853-1866,
/// 1924-1927`).
pub(super) fn compute_attack_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: Option<usize>,
    destination: [f32; 3],
) -> io::Result<bool> {
    let now = ctx.frame;
    let state = ai_mut(list, object, module);
    if state.path_timestamp >= now.wrapping_sub(2)
        && state.path.is_some()
        && state.is_blocked_and_stuck
    {
        state.ignore_collisions_until = now + 2 * LOGICFRAMES_PER_SECOND;
        state.blocked_frames = 0;
        state.is_blocked = false;
        state.is_blocked_and_stuck = false;
        return Ok(true);
    }
    let surfaces = state.locomotor_set.valid_surfaces;
    let land_bound = surfaces & surface!("AIR") == 0;
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(false);
    };
    if let Some(victim) = victim {
        if is_within_attack_range(list, ctx, object, victim, weapon)?
            && !view_blocked(list, ctx, object, module, victim)?
        {
            destroy_path(list, object, module);
            return Ok(true);
        }
    } else if is_within_attack_range_at(list, ctx, object, destination, weapon)?
        && !position_view_blocked(list, ctx, object, module, destination)?
    {
        destroy_path(list, object, module);
        return Ok(true);
    }
    if is_contact_weapon(weapon) {
        destroy_path(list, object, module);
        let state = ai_mut(list, object, module);
        if let Some(current) = state.current_locomotor {
            state.locomotor_set.locomotors[current].flags |= NO_SLOW_DOWN_AS_APPROACHING_DEST;
        }
        compute_path(list, ctx, object, module, destination)?;
        let at = list.objects[object].position;
        let layer = layer_for_destination(list, ctx, destination)?;
        let state = ai_mut(list, object, module);
        let Some(path) = &mut state.path else {
            return Ok(false);
        };
        let last = path.nodes[path.last().expect("a node")].position;
        let (dx, dy) = (destination[0] - last[0], destination[1] - last[1]);
        if dx * dx + dy * dy < (PATHFIND_CELL_SIZE_F * 3.0) * (PATHFIND_CELL_SIZE_F * 3.0) {
            path.update_last_node(destination, layer);
        }
        let last = path.nodes[path.last().expect("a node")].position;
        let (dx, dy) = (at[0] - last[0], at[1] - last[1]);
        if dx * dx + dy * dy < PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F {
            destroy_path(list, object, module);
            return Ok(false);
        }
        return Ok(true);
    }
    let Some(victim) = victim else {
        // `localVictimPos = *victimPos`, at the ground layer's height.
        let [x, y, _] = destination;
        let height = super::layer_height(list, ctx, x, y, crate::object::LAYER_GROUND)?;
        let local = [x, y, height];
        let [ox, oy, oz] = list.objects[object].position;
        if oz
            - crate::ai::clipped_layer_height(
                &list.bridges,
                &list.pathfinder,
                ctx,
                ox,
                oy,
                list.objects[object].layer,
            )?
            > 0.0
            && !land_bound
        {
            // An airborne object does not pathfind: it builds a straight
            // path to a place in range of the position.
            let approach = compute_approach_target_at(list, ctx, object, module, local, weapon)?;
            // A straight path already there, to here, stays.
            if let Some(path) = &ai(list, object, module).path {
                let close = path
                    .first()
                    .and_then(|start| path.nodes[start].next_optimized);
                if let Some(close) = close {
                    let at = path.nodes[close].position;
                    let (dx, dy) = (approach[0] - at[0], approach[1] - at[1]);
                    if path.nodes[close].next_optimized.is_none() && dx * dx + dy * dy < 0.25 {
                        return Ok(true);
                    }
                }
            }
            destroy_path(list, object, module);
            let mut path = crate::pathfind::path::Path {
                cpop_countdown: crate::pathfind::path::MAX_CPOP,
                ..crate::pathfind::path::Path::default()
            };
            path.prepend_node(approach, crate::object::LAYER_GROUND);
            let mut from = list.objects[object].position;
            from[2] = approach[2];
            path.prepend_node(from, crate::object::LAYER_GROUND);
            let first = path.first().expect("a node");
            let next = path.nodes[first].next;
            path.set_next_optimized(first, next);
            let state = ai_mut(list, object, module);
            state.path = Some(path);
            state.path_timestamp = now;
            state.blocked_frames = 0;
            state.is_blocked_and_stuck = false;
            return Ok(true);
        }
        destroy_path(list, object, module);
        list.pathfinder.ignore_obstacle = ai(list, object, module).ignore_obstacle;
        let from = list.objects[object].position;
        let mut path =
            find_attack_path_to_position(list, ctx, object, surfaces, from, local, weapon)?;
        if let Some(found) = &path {
            let goal = found.nodes[found.last().expect("a node")].position;
            if !goal_pos_within_attack_range_to_position(list, ctx, object, goal, local, weapon)? {
                let d = [goal[0] - from[0], goal[1] - from[1], goal[2] - from[2]];
                if goal_offset_length(d) < 3.0 * PATHFIND_CELL_SIZE_F {
                    let mut to = from;
                    adjust_destination(list, ctx, object, &mut to)?;
                    let downhill = ai(list, object, module).locomotor_set.downhill_only;
                    path = find_closest_path(
                        list, ctx, object, surfaces, downhill, from, &mut to, false, 0.2,
                    )?;
                }
                if path.is_none() {
                    ai_mut(list, object, module).path = None;
                    return Ok(false);
                }
            }
        }
        let mut blocked_by_ally = false;
        if let Some(found) = &path {
            let goal = found.nodes[found.last().expect("a node")].position;
            let layer = crate::object::layer_for_destination(list, ctx, goal)?;
            update_goal(list, ctx, object, goal, layer)?;
            blocked_by_ally = found.blocked_by_ally;
        }
        ai_mut(list, object, module).path = path;
        if blocked_by_ally
            && !kind_of!(
                &ctx.things.templates[list.objects[object].template],
                "NO_COLLIDE"
            )
        {
            super::moving::move_allies(list, ctx, object, module)?;
        }
        list.pathfinder.ignore_obstacle = INVALID_ID;
        let state = ai_mut(list, object, module);
        state.path_timestamp = now;
        state.blocked_frames = 0;
        state.is_blocked_and_stuck = false;
        return Ok(state.path.is_some());
    };
    let v = &list.objects[victim];
    let position = if kind_of!(&ctx.things.templates[v.template], "BRIDGE") {
        let points = crate::terrain::get_bridge_attack_points(&list.bridges, v.id, v.position);
        let dist_sqr1 = boundary_distance_3d_from(list, points[0], object, f32::MAX).1;
        let dist_sqr2 = boundary_distance_3d_from(list, points[1], object, f32::MAX).1;
        if dist_sqr2 < dist_sqr1 {
            points[1]
        } else {
            points[0]
        }
    } else {
        v.position
    };
    let (x, y) = (position[0], position[1]);
    let height = super::layer_height(list, ctx, x, y, v.layer)?;
    let local = [x, y, height];
    let [ox, oy, oz] = list.objects[object].position;
    if oz
        - crate::ai::clipped_layer_height(
            &list.bridges,
            &list.pathfinder,
            ctx,
            ox,
            oy,
            list.objects[object].layer,
        )?
        > 0.0
        && !land_bound
    {
        let approach = compute_approach_target(list, ctx, object, module, victim, weapon)?;
        // A straight path already there, to here, stays.
        if let Some(path) = &ai(list, object, module).path {
            let close = path
                .first()
                .and_then(|start| path.nodes[start].next_optimized);
            if let Some(close) = close {
                let at = path.nodes[close].position;
                let (dx, dy) = (approach[0] - at[0], approach[1] - at[1]);
                if path.nodes[close].next_optimized.is_none() && dx * dx + dy * dy < 0.25 {
                    return Ok(true);
                }
            }
        }
        destroy_path(list, object, module);
        let mut path = crate::pathfind::path::Path {
            cpop_countdown: crate::pathfind::path::MAX_CPOP,
            ..crate::pathfind::path::Path::default()
        };
        path.prepend_node(approach, crate::object::LAYER_GROUND);
        let mut from = list.objects[object].position;
        from[2] = approach[2];
        path.prepend_node(from, crate::object::LAYER_GROUND);
        let first = path.first().expect("a node");
        let next = path.nodes[first].next;
        path.set_next_optimized(first, next);
        let state = ai_mut(list, object, module);
        state.path = Some(path);
        state.path_timestamp = now;
        state.blocked_frames = 0;
        state.is_blocked_and_stuck = false;
        return Ok(true);
    }
    destroy_path(list, object, module);
    list.pathfinder.ignore_obstacle = ai(list, object, module).ignore_obstacle;
    let from = list.objects[object].position;
    let mut path = find_attack_path(list, ctx, object, surfaces, from, victim, local, weapon)?;
    if let Some(found) = &path {
        let goal = found.nodes[found.last().expect("a node")].position;
        if !is_goal_pos_within_attack_range(list, ctx, object, goal, victim, weapon)? {
            let d = [goal[0] - from[0], goal[1] - from[1], goal[2] - from[2]];
            if goal_offset_length(d) < 3.0 * PATHFIND_CELL_SIZE_F {
                let mut to = from;
                adjust_destination(list, ctx, object, &mut to)?;
                let downhill = ai(list, object, module).locomotor_set.downhill_only;
                path = find_closest_path(
                    list, ctx, object, surfaces, downhill, from, &mut to, false, 0.2,
                )?;
            }
            if path.is_none() {
                ai_mut(list, object, module).path = None;
                return Ok(false);
            }
        }
    }
    let mut blocked_by_ally = false;
    if let Some(found) = &path {
        let goal = found.nodes[found.last().expect("a node")].position;
        let layer = crate::object::layer_for_destination(list, ctx, goal)?;
        update_goal(list, ctx, object, goal, layer)?;
        blocked_by_ally = found.blocked_by_ally;
    }
    let found = path.is_some();
    ai_mut(list, object, module).path = path;
    if blocked_by_ally
        && !kind_of!(
            &ctx.things.templates[list.objects[object].template],
            "NO_COLLIDE"
        )
    {
        super::moving::move_allies(list, ctx, object, module)?;
    }
    list.pathfinder.ignore_obstacle = INVALID_ID;
    let state = ai_mut(list, object, module);
    state.path_timestamp = now;
    state.blocked_frames = 0;
    state.is_blocked_and_stuck = false;
    // `computeAttackPath` returns whether it has a path; a failed attack
    // path falls back to an ordinary one in `doPathfind`.
    Ok(found)
}

/// `AIAttackState::onEnter`'s `MM_Action_Attack` check, for a position.
fn position_mood_allows_attack(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "INFANTRY") && kind_of!(thing, "IGNORED_IN_GUI") {
        return true;
    }
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].player_type == PlayerType::Human
        || ai(list, object, module).attitude != super::AI_SLEEP
}

/// `privateAttackPosition`'s last step: the shot limit goes on the weapon
/// that is current after the attack's entry, whether or not it ended there.
pub(crate) fn set_max_shot_count(list: &mut ObjectList, object: usize, max_shots: i32) {
    let set = &mut list.objects[object].weapon_set;
    let current = set.current;
    if let Some(weapon) = set.weapons.get_mut(current).and_then(Option::as_mut) {
        weapon.max_shot_count = max_shots;
    }
}

/// `AIUpdateInterface::privateAttackPosition`, for tests and later script or
/// button wiring: a continue-range weapon looks for an attackable object
/// near the point first, retargeting it (and limiting a fall-through attack
/// to one shot); a contact weapon whose point cannot be pathed to moves to a
/// pathable point at most 100 from it (`findPositionAround`'s default
/// maximum); a player's point is clipped into the map; the machine's goal
/// object is cleared, its goal position is the point, and the attack
/// sub-machine starts in its position form. The ordinary update dispatch
/// drives the position aim and fire states. An immobile source's failed
/// approach falls into the position aim when the point is in range and in
/// view, as EA's default aim state would have started. A turreted unit's
/// current-weapon turret takes the position as the approach starts, as EA
/// calls `setTurretTargetPosition` there.
pub fn ai_attack_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    // `aiDoCommand`'s gate, after the overrides' own early work.
    if super::hunt::refuses_command(list, ctx, object, module, source) {
        return Ok(());
    }
    // `aiAttackPosition` goes through `aiDoCommand`, whose subclasses come
    // first: an assault transport resets its orders, a hacker waits to
    // pack, and a jet may take the command to itself; a jet's base order
    // also ends any guard's interrupt-for-reload (`JetAIUpdate::aiDoCommand`,
    // `reference/ea-JetAIUpdate.cpp:2467-2482`).
    if super::jet::intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::AttackPosition { pos, max_shots },
        source,
    )? {
        return Ok(());
    }
    // `TransportAIUpdate::privateAttackPosition`: the passengers of a
    // transport that lets them fire take a player's or a script's order
    // first (`reference/ea-TransportAIUpdate.cpp:157-196`).
    for passenger in
        super::attack::transport_passengers_to_order(list, ctx, object, module, source)?
    {
        if !super::attack::transport_passenger_takes_orders(list, ctx, passenger) {
            continue;
        }
        if let Some(passenger_module) = crate::pathfind::ai_module(list, passenger) {
            ai_attack_position(
                list,
                ctx,
                passenger,
                passenger_module,
                pos,
                max_shots,
                source,
            )?;
        }
    }
    let mut max_shots = max_shots;
    let mut local = pos;
    if let Some(weapon) = current_template(list, ctx, object) {
        if weapon.continue_attack_range > 0.0 {
            // The original sets IGNORING_STEALTH around the search so a
            // nearby mine or other stealthed object can be found.
            list.objects[object].status |= status_bit!("IGNORING_STEALTH");
            let found = crate::partition::closest_object_to_position(
                list,
                local,
                weapon.continue_attack_range,
                |other| {
                    Ok(super::mood::is_able_to_attack_specific_object(
                        list, ctx, object, other, source,
                    )? && list.objects[other].off_map == list.objects[object].off_map)
                },
            );
            list.objects[object].status &= !status_bit("IGNORING_STEALTH");
            if let Some(victim) = found? {
                return super::attack::ai_attack_object_with_max_shots(
                    list, ctx, object, module, victim, max_shots, source,
                );
            }
            // No target: a position attack is allowed only one shot.
            max_shots = 1;
        }
        if is_contact_weapon(weapon) {
            let surfaces = ai(list, object, module).locomotor_set.valid_surfaces;
            let from = list.objects[object].position;
            if !client_safe_quick_does_path_exist(list, ctx, surfaces, from, local)? {
                if let Some(found) =
                    find_position_around(list, ctx, local, 100.0, ANY_Z_DELTA, Some(object))?
                {
                    local = found;
                }
            }
        }
    }
    exit_state_to_clear(list, ctx, object, module)?;
    destroy_path(list, object, module);
    local = set_goal_position_clipped(list, ctx, object, module, local, source);
    wake_up_now(list, ctx, object, module);
    let pursue_move = super::attack::fresh_attack_move(list, object, module);
    let approach_move = pursue_move.clone();
    let new_state = Box::new(AttackState {
        stage: AttackStage::Aim,
        goal: INVALID_ID,
        victim_team: None,
        original_victim_pos: local,
        can_turn_in_place: false,
        set_locomotor: false,
        pursue_move,
        approach_move,
        initial_pursue: true,
        initial_approach: true,
        prev_victim_pos: [0.0; 3],
        approach_timestamp: 0,
        stop_if_in_range: false,
        locked_weapon_on_enter: None,
        follow: false,
        owner_goal: None,
    });
    {
        let state = ai_mut(list, object, module);
        state.last_command_source = source;
        let machine = state.machine.as_mut().expect("a machine");
        machine.goal_position = local;
        machine.goal_object = INVALID_ID;
        machine.sleep_till = 0;
        machine.state = AiStateId::Attack(new_state);
    }
    if !position_mood_allows_attack(list, ctx, object, module)
        || list.objects[object].status & status_bit!("UNDER_CONSTRUCTION") != 0
        || (super::attack::is_out_of_ammo(list, ctx, object)
            && !kind_of!(
                &ctx.things.templates[list.objects[object].template],
                "PROJECTILE"
            ))
    {
        exit_attack(list, ctx, object, module)?;
        super::moving::enter_idle(list, ctx, object, module);
        set_max_shot_count(list, object, max_shots);
        return Ok(());
    }
    super::attack::update_weapon_set(list, ctx, object);
    let (current, locked) = {
        let set = &mut list.objects[object].weapon_set;
        if set.lock == WeaponLock::NotLocked {
            set.current = 0;
        }
        (set.current, set.lock)
    };
    super::attack::adjust_model_condition_for_weapon_status(list, ctx, object);
    if locked != WeaponLock::NotLocked && list.objects[object].weapon_set.weapons[current].is_some()
    {
        attack(list, object, module).locked_weapon_on_enter = Some(current);
    }
    if let Some(weapon) = list.objects[object].weapon_set.weapons[current].as_mut() {
        weapon.max_shot_count = NO_MAX_SHOTS_LIMIT;
    }
    if current_template(list, ctx, object).is_some_and(|w| w.continue_attack_range > 0.0) {
        list.objects[object].status |= status_bit!("IGNORING_STEALTH");
    }
    // `AttackStateMachine::initDefaultState`: the sub-machine starts in
    // `AIM_AT_TARGET`, and only `outOfWeaponRangePosition` moves it on to
    // the chase, which for a position is the approach. A position already
    // in range is aimed at without asking the pathfinder for a path.
    let step = super::attack::init_position_sub_state(list, ctx, object, module)?;
    // `privateAttackPosition` sets the limit after `setState`, on whatever
    // weapon is then current, even when the attack's entry has already ended.
    set_max_shot_count(list, object, max_shots);
    if step == Step::Continue {
        list.objects[object].status |= status_bit!("IS_ATTACKING");
        list.objects[object].module_conditions |= crate::art::condition_bit("ATTACKING");
    } else {
        exit_attack(list, ctx, object, module)?;
        super::moving::enter_idle(list, ctx, object, module);
    }
    Ok(())
}

#[cfg(test)]
mod goal_length_tests {
    use super::*;

    #[test]
    fn goal_offset_length_adds_y_last_as_retail_inlines_it() {
        // (x*x + z*z) + y*y; x-first summation gives 0x43cd_d9ce.
        let d = [-188.46f32, 295.53, 215.97];
        assert_eq!(goal_offset_length(d).to_bits(), 0x43cd_d9cd);
    }
}
