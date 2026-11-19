// Based on EA's AIUpdate.cpp, AI.cpp, PartitionManager.cpp and Object.cpp;
// see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIUpdateInterface::getNextMoodTarget` and `AI::findClosestEnemy`: what
//! a unit looks for around it when it is free to acquire a target, and
//! the attack filters that decide whether it could. Attacking it is not
//! ported yet.

use super::moving::FACTION_STRUCTURES;
use super::{ai, ai_mut, OBJECT_STATUS_IS_USING_ABILITY, OBJECT_STATUS_SOLD};
use super::{AAS_IDLE, AI_SLEEP, OBJECT_STATUS_AIRBORNE_TARGET, OBJECT_STATUS_STEALTHED};
use crate::contain::{
    contain_module_data, is_contact_weapon, is_damage_weapon, is_passenger_allowed_to_fire,
    relationship,
};
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{AiStateId, CommandSource, ModuleKind, ModuleState};
use crate::object::{
    find_weapon_template_set, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{
    boundary_distance_2d, boundary_distance_2d_to_position, closest_object, is_garrisonable,
    objects_in_range, relationship_to_default_team, DistanceCalc,
};
use crate::pathfind::search::is_view_blocked_by_obstacle;
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::player::{PlayerType, Relationship};
use crate::upgrade::{controlling_player, module_data};
use crate::weapon::{compute_bonus, Weapon, WeaponStatus, BONUS_DAMAGE, BONUS_RANGE};
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::GEOMETRY_NAMES;
use iron_dunes_data::weapon::{
    WeaponBonus, WeaponTemplate, WEAPON_ANTI_AIRBORNE_INFANTRY, WEAPON_ANTI_AIRBORNE_VEHICLE,
    WEAPON_ANTI_BALLISTIC_MISSILE, WEAPON_ANTI_GROUND, WEAPON_ANTI_MINE, WEAPON_ANTI_PARACHUTE,
    WEAPON_ANTI_PROJECTILE, WEAPON_ANTI_SMALL_MISSILE, WEAPON_RELOAD_NAMES,
};
use std::f32::consts::PI;
use std::io;

/// `AI_NORMAL`, the attitude a team's common target needs.
const AI_NORMAL: i32 = 0;
/// `AAS_Idle_Stealthed`, `AAS_Idle_Not_While_Attacking` and
/// `AAS_Idle_Attack_Buildings`.
const AAS_IDLE_STEALTHED: u32 = 0x02;
const AAS_IDLE_NOT_WHILE_ATTACKING: u32 = 0x08;
const AAS_IDLE_ATTACK_BUILDINGS: u32 = 0x10;
/// `AI_PASSIVE`, `AI_ALERT` and `AI_AGGRESSIVE`.
const AI_PASSIVE: i32 = -1;
const AI_ALERT: i32 = 1;
const AI_AGGRESSIVE: i32 = 2;
/// `OBJECT_STATUS_NO_ATTACK` and `OBJECT_STATUS_CAN_ATTACK`.
const OBJECT_STATUS_NO_ATTACK: u128 = 1 << 6;
const OBJECT_STATUS_CAN_ATTACK: u128 = 1 << 2;
/// `DISABLED_HACKED`, `DISABLED_EMP` and `DISABLED_SUBDUED`.
const DISABLED_HACKED: u32 = 1 << 1;
const DISABLED_EMP: u32 = 1 << 2;
pub(super) const DISABLED_SUBDUED: u32 = 1 << 10;
/// `UNDERSIZE`, of a weapon's range.
const RANGE_UNDERSIZE: f32 = PATHFIND_CELL_SIZE_F * 0.25;

/// `AIStateMachine::isInAttackState`: the current state, or the attack its
/// machine is in, is an attack. A machine with no current state counts as
/// attacking (`m_currentState ? m_currentState->isAttack() : true`,
/// `reference/ea-StateMachine.h:268`), as it counts as idle.
pub fn is_in_attack_state(list: &ObjectList, object: usize, module: usize) -> bool {
    match ai(list, object, module)
        .machine
        .as_ref()
        .map(|machine| &machine.state)
    {
        None | Some(AiStateId::Stateless) => true,
        Some(AiStateId::Attack(_)) => true,
        Some(AiStateId::Hunt(state)) => state.attack.is_some(),
        Some(AiStateId::AttackMoveTo(state)) => state.attack.is_some(),
        Some(AiStateId::FollowWaypointPath(state)) => state.attack_follow && state.attack.is_some(),
        // `AIGuardState::isAttack` asks its machine's state; only an
        // `AIGuardMachine`'s attacking states say so. No state of an
        // `AIGuardRetaliateMachine` or `AITNGuardMachine` overrides
        // `State::isAttack` (`AIGuardRetaliate.h`, `AITNGuard.h`), so a
        // retaliating or tunnel guard is never attacking.
        Some(AiStateId::Guard(state)) => {
            !state.retaliate && !state.tunnel_network && state.attack.is_some()
        }
        _ => false,
    }
}

/// `getNextMoodTarget(calledByAI, calledDuringIdle)`: nothing for the dead,
/// those using an ability, modules that do not acquire enemies while idle,
/// or an attacking unit whose bit says not while attacking; a stealthed idle
/// unit only if it may. Called by the AI, a team's common target comes first;
/// before the next mood check, nothing; at it, the check after is set, with a
/// random offset the first time. Then the closest enemy in the mood's range is
/// looked for, a human's unit asked by the AI only within attack range and
/// out of the fog. A passive computer unit looks only at whoever last
/// damaged it.
pub(crate) fn next_mood_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    called_by_ai: bool,
    called_during_idle: bool,
) -> io::Result<Option<usize>> {
    let o = &list.objects[object];
    if o.effectively_dead || o.status & OBJECT_STATUS_IS_USING_ABILITY != 0 {
        return Ok(None);
    }
    let data = module_data(list, ctx, object, module).and_then(ModuleData::ai_update);
    let data = data.expect("AI module data");
    let (acquire, check_rate) = (
        data.auto_acquire_enemies_when_idle,
        data.mood_attack_check_rate as i32,
    );
    if called_during_idle && acquire & AAS_IDLE == 0 {
        return Ok(None);
    }
    // The bit's name says idle, but the original tests it whatever
    // `calledDuringIdle` says, before the stealth, timer and mood branches.
    if acquire & AAS_IDLE_NOT_WHILE_ATTACKING != 0 && is_in_attack_state(list, object, module) {
        return Ok(None);
    }
    // `canAutoAcquireWhileStealthed`: stealth granted by a special power
    // (the GPS Scrambler's, on every unit that takes it) never keeps a unit
    // from acquiring; otherwise the data's `Stealthed` flag decides.
    if called_during_idle
        && o.status & OBJECT_STATUS_STEALTHED != 0
        && acquire & AAS_IDLE_STEALTHED == 0
        && !crate::stealth::stealth_of(list, ctx, object)
            .is_some_and(|(_, d)| d.granted_by_special_power)
    {
        if o.contained_by.is_none() {
            return Ok(None);
        }
        if !is_passenger_allowed_to_fire(list, ctx, o.contained_by.expect("contained"), None)? {
            return Ok(None);
        }
    }
    // A team attacking in common: its target, if this unit could attack it.
    let team = list.objects[object].team;
    if called_by_ai
        && ctx.teams.prototypes[ctx.teams.teams[team].prototype]
            .template
            .attack_common_target
    {
        if let Some(target) = super::hunt::team_target_object(list, ctx, team) {
            if is_able_to_attack_specific_object(list, ctx, object, target, CommandSource::Ai)?
                && ai(list, object, module).attitude >= AI_NORMAL
            {
                return Ok(Some(target));
            }
        }
    }
    if called_by_ai {
        let now = ctx.frame;
        let state = ai_mut(list, object, module);
        if now < state.next_mood_check_time {
            return Ok(None);
        }
        let mut next = now.wrapping_add_signed(check_rate);
        if state.randomly_offset_mood_check {
            let half_rate = check_rate >> 1;
            next = next.wrapping_add_signed(ctx.random.inclusive_i32(-half_rate, half_rate));
            state.randomly_offset_mood_check = false;
        }
        state.next_mood_check_time = next;
    }

    let mut range = mood_vision_range(list, ctx, object, module)?;
    if range <= 0.0 {
        return Ok(None);
    }
    if let Some(container) = list.objects[object].contained_by {
        range += bounding_circle_radius(&list.objects[container].geometry);
    }
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type == PlayerType::Human;
    if !is_human && ai(list, object, module).attitude == AI_PASSIVE {
        let o = &list.objects[object];
        let Some(ModuleState::ActiveBody(body)) = o.body.map(|m| &o.modules[m].state) else {
            return Ok(None);
        };
        if DAMAGE_TYPE_NAMES[body.last_damage_type] != "HEALING" {
            return Ok(list.find(body.last_damage_source));
        }
    }
    let attack_buildings = acquire & AAS_IDLE_ATTACK_BUILDINGS != 0;
    let attack_info = ai(list, object, module).attack_info;
    let thing = &ctx.things.templates[list.objects[object].template];
    find_closest_enemy(
        list,
        ctx,
        object,
        EnemySearch {
            range,
            attack_buildings,
            // `AI::WITHIN_ATTACK_RANGE` and `AI::UNFOGGED` are only for a
            // human's unit asked by the AI: a forced retarget searches the
            // whole mood range.
            within_range_and_clear: called_by_ai && is_human,
            can_see: ctx.ai_data.attack_uses_line_of_sight
                && kind_of!(thing, "ATTACK_NEEDS_LINE_OF_SIGHT"),
            ignore_insignificant: ctx.ai_data.attack_ignore_insignificant_buildings,
            attack_info,
            area: None,
        },
    )
}

/// `AI::getAdjustedVisionRangeForObject` with `AI_VISIONFACTOR_OWNERTYPE`
/// and `AI_VISIONFACTOR_MOOD`.
fn mood_vision_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<f32> {
    adjusted_vision_range(list, ctx, object, module, false)
}

/// `AI::getAdjustedVisionRangeForObject` with `AI_VISIONFACTOR_OWNERTYPE`,
/// `AI_VISIONFACTOR_MOOD` and, for a guard's inner range,
/// `AI_VISIONFACTOR_GUARDINNER`.
pub(super) fn adjusted_vision_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    inner: bool,
) -> io::Result<f32> {
    let o = &list.objects[object];
    if o.contained_by.is_some() {
        return largest_weapon_range(list, ctx, object);
    }
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type == PlayerType::Human;
    let data = ctx.ai_data;
    if is_human {
        let modifier = if inner {
            data.guard_inner_modifier_human
        } else {
            data.guard_outer_modifier_human
        };
        return Ok(o.vision_range * modifier);
    }
    let modifier = if inner {
        data.guard_inner_modifier_ai
    } else {
        data.guard_outer_modifier_ai
    };
    let range = o.vision_range * modifier;
    Ok(match ai(list, object, module).attitude {
        AI_SLEEP => 0.0,
        AI_ALERT => range * data.alert_range_modifier,
        AI_AGGRESSIVE => range * data.aggressive_range_modifier,
        _ => range,
    })
}

/// The templates of the weapons in the object's current weapon set, by
/// slot. A weapon's own state is not needed to see what it can reach.
pub(super) fn current_weapons<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> [Option<&'a WeaponTemplate>; 3] {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let weapons = find_weapon_template_set(thing, o.weapon_set_flags)
        .map(|set| thing.weapon_sets[set].weapons)
        .unwrap_or_default();
    weapons.map(|key| key.and_then(|key| ctx.weapons.get(key)))
}

/// `WeaponTemplate::getAttackRange`, a quarter cell undersized so the goal
/// does not teeter on the edge of firing range.
pub(super) fn attack_range(weapon: &WeaponTemplate, bonus: &WeaponBonus) -> f32 {
    (weapon.attack_range * bonus[BONUS_RANGE] - RANGE_UNDERSIZE).max(0.0)
}

/// `Object::getLargestWeaponRange`; -1 without a weapon.
fn largest_weapon_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<f32> {
    let mut largest = -1.0;
    for weapon in current_weapons(list, ctx, object).into_iter().flatten() {
        let bonus = compute_bonus(list, ctx, object, weapon)?;
        let range = attack_range(weapon, &bonus);
        if range > largest {
            largest = range;
        }
    }
    Ok(largest)
}

/// The qualifiers of `AI::findClosestEnemy`. `within_range_and_clear` is a
/// human's: only targets in weapon range and clear of fog. `area` is the
/// optional `PartitionFilterPolygonTrigger`.
struct EnemySearch {
    range: f32,
    attack_buildings: bool,
    within_range_and_clear: bool,
    can_see: bool,
    ignore_insignificant: bool,
    attack_info: Option<usize>,
    area: Option<usize>,
}

/// `findClosestEnemy` with `CAN_ATTACK` alone, which is what a hunt or an
/// area's attack asks: anything it could attack, seen or not, in the area if
/// there is one, buildings only if they can attack.
pub(super) fn find_enemy_anywhere(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    range: f32,
    attack_info: Option<usize>,
    area: Option<usize>,
) -> io::Result<Option<usize>> {
    find_closest_enemy(
        list,
        ctx,
        object,
        EnemySearch {
            range,
            attack_buildings: false,
            within_range_and_clear: false,
            can_see: false,
            ignore_insignificant: false,
            attack_info,
            area,
        },
    )
}

/// `AI::findClosestEnemy` with `CAN_ATTACK` and the attack filters the
/// call asks for, in their order. With an attack priority set other than
/// the default, the best of them by the set's priority, less a little for
/// distance, rather than the closest.
fn find_closest_enemy(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    search: EnemySearch,
) -> io::Result<Option<usize>> {
    if !is_able_to_attack(list, ctx, object)? {
        return Ok(None);
    }
    let EnemySearch {
        range,
        attack_buildings,
        within_range_and_clear,
        can_see,
        ignore_insignificant,
        attack_info,
        area,
    } = search;
    let trigger = area.and_then(|area| ctx.terrain?.polygon_triggers.get(area));
    let allow = |other: usize| {
        if !live_map_enemy(list, ctx, object, other)
            || (!attack_buildings && !allow_building(list, ctx, object, other)?)
        {
            return Ok(false);
        }
        if within_range_and_clear {
            let mut in_range = false;
            for weapon in current_weapons(list, ctx, object).into_iter().flatten() {
                if is_within_attack_range(list, ctx, object, other, weapon)? {
                    in_range = true;
                    break;
                }
            }
            if !in_range {
                return Ok(false);
            }
        }
        if can_see && !has_line_of_sight(list, ctx, object, other)? {
            return Ok(false);
        }
        if !is_able_to_attack_specific_object(list, ctx, object, other, CommandSource::Ai)? {
            return Ok(false);
        }
        if within_range_and_clear && !is_clear_of_fog(list, ctx, object, other) {
            return Ok(false);
        }
        if ignore_insignificant && is_insignificant_building(list, ctx, other) {
            return Ok(false);
        }
        if !allow_stealthed_and_undetected(list, ctx, object, other)? {
            return Ok(false);
        }
        Ok(trigger.is_none_or(|trigger| {
            let [x, y, _] = list.objects[other].position;
            trigger.point_in_trigger([x as i32, y as i32])
        }))
    };
    let info = attack_info
        .filter(|&info| info != 0)
        .and_then(|info| list.scripts.as_ref()?.attack_infos.get(info));
    let Some(info) = info else {
        return closest_object(list, object, range, allow);
    };
    // ITER_SORTED_NEAR_TO_FAR.
    let distance = |other: usize| boundary_distance_2d(list, object, other, f32::MAX).1;
    let mut enemies: Vec<_> =
        objects_in_range(list, object, range, DistanceCalc::BoundingSphere2d, allow)?
            .into_iter()
            .map(|enemy| (distance(enemy), enemy))
            .collect();
    enemies.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut scored = Vec::new();
    for (dist_sqr, enemy) in enemies {
        let mut priority = info.priority(list.objects[enemy].template);
        if priority == 0 {
            continue; // Zero priority targets are not attacked.
        }
        // A rider of higher priority makes its container that.
        for rider in crate::ai::group::rider_list(list, ctx, enemy) {
            priority = priority.max(info.priority(list.objects[rider].template));
        }
        scored.push((enemy, priority, dist_sqr));
    }
    Ok(best_by_priority(
        &scored,
        ctx.ai_data.attack_priority_distance_modifier,
    ))
}

/// The filters and `getClosestObject` of `lookForInnerTarget`: the closest
/// enemy it can attack, by its center, in the area and flying if asked.
pub(super) fn find_guard_target(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
    range: f32,
    area: Option<usize>,
    flying_only: bool,
) -> io::Result<Option<usize>> {
    let trigger = area.and_then(|area| ctx.terrain?.polygon_triggers.get(area));
    crate::partition::closest_object_to_position(list, pos, range, |other| {
        if !live_map_enemy(list, ctx, object, other)
            || !is_able_to_attack_specific_object(list, ctx, object, other, CommandSource::Ai)?
        {
            return Ok(false);
        }
        let [x, y, _] = list.objects[other].position;
        if trigger.is_some_and(|trigger| !trigger.point_in_trigger([x as i32, y as i32])) {
            return Ok(false);
        }
        Ok(!flying_only || is_using_airborne_locomotor(list, ctx, other))
    })
}

/// `Object::isUsingAirborneLocomotor`.
pub(crate) fn is_using_airborne_locomotor(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    crate::pathfind::ai_module(list, object).is_some_and(|ai| {
        super::locomotion::current_locomotor_surfaces(list, ctx, object, ai)
            .is_some_and(|surfaces| surfaces & surface!("AIR") != 0)
    })
}

/// The end of `findClosestEnemy`: of targets near to far, the best priority
/// after a point off for each `modifier` of distance, never below one. Equals
/// go to the higher priority, then to the nearer.
fn best_by_priority(scored: &[(usize, i32, f32)], modifier: f32) -> Option<usize> {
    let mut best = None;
    let (mut effective_priority, mut actual_priority) = (0, 0);
    for &(enemy, priority, dist_sqr) in scored {
        let modified = (priority - (dist_sqr.sqrt() / modifier) as i32).max(1);
        if modified > effective_priority
            || (modified == effective_priority && priority > actual_priority)
        {
            effective_priority = modified;
            actual_priority = priority;
            best = Some(enemy);
        }
    }
    best
}

/// The top of an object's geometry, where its eyes are
/// (`GeometryInfo::getMaxHeightAbovePosition`).
pub(super) fn eyes(list: &ObjectList, object: usize) -> [f32; 3] {
    let o = &list.objects[object];
    let [x, y, z] = o.position;
    let above = if GEOMETRY_NAMES[o.geometry.geometry_type] == "SPHERE" {
        o.geometry.major_radius
    } else {
        o.geometry.height
    };
    [x, y, z + above]
}

/// `PartitionFilterLineOfSight`: `isClearLineOfSightTerrain` from eye to
/// eye, and no obstacle in `isViewBlockedByObstacle`, which ignores flying
/// victims and checks the terrain again for mobile attackers: from
/// `getFiringLineOfSightOrigin` to the victim's center.
pub(crate) fn has_line_of_sight(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    other: usize,
) -> io::Result<bool> {
    let Some(terrain) = ctx.terrain else {
        return Ok(false);
    };
    if !terrain.is_clear_line_of_sight(eyes(list, me), eyes(list, other)) {
        return Ok(false);
    }
    // `Object::isSignificantlyAboveTerrain` measures from the object's layer.
    if super::chase::is_significantly_above_terrain(list, ctx, other) {
        return Ok(true);
    }
    let v = &list.objects[other];
    let thing = &ctx.things.templates[list.objects[me].template];
    // `isAttackViewBlockedByObstacle` blocks nothing unless attacks use line
    // of sight and the looker needs it (`reference/ea-AIPathfind.cpp:9393-9404`);
    // the mood's search only asks then, but a special ability's approach asks
    // for any unit.
    if !ctx.ai_data.attack_uses_line_of_sight || !kind_of!(thing, "ATTACK_NEEDS_LINE_OF_SIGHT") {
        return Ok(true);
    }
    // `attacker->getCurrentWeapon()`: the weapon in the current slot, which
    // for a unit with only a secondary weapon is not the primary.
    if super::attack::current_template(list, ctx, me).is_some() && !kind_of!(thing, "IMMOBILE") {
        let [x, y, z] = v.position;
        let center = if GEOMETRY_NAMES[v.geometry.geometry_type] == "SPHERE" {
            z
        } else {
            z + v.geometry.height * 0.5
        };
        if !terrain.is_clear_line_of_sight(eyes(list, me), [x, y, center]) {
            return Ok(false);
        }
    }
    let (at, to) = (list.objects[me].position, list.objects[other].position);
    Ok(!is_view_blocked_by_obstacle(list, me, at, other, to)?)
}

pub(crate) fn within_attack_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    target: usize,
    weapon: &WeaponTemplate,
) -> io::Result<bool> {
    is_within_attack_range(list, ctx, source, target, weapon)
}

/// `Weapon::isWithinAttackRange` of an object, measured 2D between
/// bounding spheres. A bridge is measured to the first of its attack
/// points that is in range, as the original tries the other only then.
pub fn is_within_attack_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    target: usize,
    weapon: &WeaponTemplate,
) -> io::Result<bool> {
    let bonus = compute_bonus(list, ctx, source, weapon)?;
    let range = attack_range(weapon, &bonus);
    let dist_sqr = if kind_of!(
        &ctx.things.templates[list.objects[target].template],
        "BRIDGE"
    ) {
        let (id, position) = (list.objects[target].id, list.objects[target].position);
        let points = crate::terrain::get_bridge_attack_points(&list.bridges, id, position);
        let mut dist_sqr = boundary_distance_2d_to_position(list, source, points[0]);
        if dist_sqr > range * range {
            dist_sqr = boundary_distance_2d_to_position(list, source, points[1]);
        }
        dist_sqr
    } else {
        boundary_distance_2d(list, source, target, f32::MAX).1
    };
    let minimum = (weapon.minimum_attack_range - RANGE_UNDERSIZE).max(0.0);
    if dist_sqr < minimum * minimum || dist_sqr > range * range {
        return Ok(false);
    }
    // A contact weapon against a structure must actually touch it, not
    // merely be in range: the original iterates the source's potential
    // collisions (its geometry at its position, unrotated) and accepts only
    // the target.
    if is_contact_weapon(weapon)
        && kind_of!(
            &ctx.things.templates[list.objects[target].template],
            "STRUCTURE"
        )
        && !contact_collision(list, source, target)?
    {
        return Ok(false);
    }
    Ok(true)
}

/// `Weapon::isSourceObjectWithGoalPositionWithinAttackRange` at a victim:
/// the bounding-circle distance across the ground as if the source stood at
/// the goal (`getGoalDistanceSquared`), between the minimum and the range.
fn is_within_attack_range_from(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    goal: [f32; 3],
    target: usize,
    weapon: &WeaponTemplate,
) -> io::Result<bool> {
    let (s, t) = (&list.objects[source], &list.objects[target]);
    let dx = t.position[0] - goal[0];
    let dy = t.position[1] - goal[1];
    let actual = dx * dx + dy * dy;
    let total = bounding_circle_radius(&s.geometry) + bounding_circle_radius(&t.geometry);
    let mut dist_sqr = actual;
    if total > 0.0 {
        let shrunken = actual.sqrt() - total;
        dist_sqr = if shrunken <= 0.0 {
            0.0
        } else {
            shrunken * shrunken
        };
    }
    let bonus = compute_bonus(list, ctx, source, weapon)?;
    let range = attack_range(weapon, &bonus);
    let minimum = (weapon.minimum_attack_range - RANGE_UNDERSIZE).max(0.0);
    Ok(dist_sqr >= minimum * minimum && dist_sqr <= range * range)
}

/// `PartitionManager::iteratePotentialCollisions` at a source, asked whether
/// it may hit one target: the source's geometry at its position, unrotated,
/// against the objects within 1.1 times its bounding sphere. `Weapon` takes
/// the default `use2D = false`, so that range is measured in 3D from the
/// bare position to the target's bounding-sphere centre: a structure on
/// higher ground may be out of it even when the cylinders overlap.
fn contact_collision(list: &ObjectList, source: usize, target: usize) -> io::Result<bool> {
    let s = &list.objects[source];
    let them = crate::ai_player::potential_collisions(list, s.geometry, s.position, 0.0, false)?;
    Ok(them.contains(&target))
}

/// `Object::getAbleToAttackSpecificObject` for a new target, as
/// `PartitionFilterPossibleToAttack` asks: whether it is possible, now or
/// after moving. A player's source also rejects an ally, a neutral that is
/// not script-targetable (a neutral mine is allowed), and an enclosed
/// rider. (A masked victim is the enclosed kind of passenger.)
pub fn is_able_to_attack_specific_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
    command_source: CommandSource,
) -> io::Result<bool> {
    is_able_to_attack_specific_object_forced(list, ctx, source, victim, command_source, false)
}

/// [`is_able_to_attack_specific_object`] for an attack type that may be
/// forced (`ATTACK_NEW_TARGET_FORCED`, `ATTACK_CONTINUED_TARGET_FORCED`).
/// A forced attack on something its own controlling player controls
/// (`sameOwnerForceAttack`), or on a disguised `DISGUISER`, is not
/// prevented by stealth (`WeaponSet::getAbleToAttackSpecificObject`). The
/// relationship test's forced exception is still selected by the caller's
/// command source.
pub fn is_able_to_attack_specific_object_forced(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
    command_source: CommandSource,
    forced: bool,
) -> io::Result<bool> {
    able_to_attack_specific_object(list, ctx, source, victim, command_source, forced, false)
}

/// [`is_able_to_attack_specific_object`] as `ATTACK_TUNNEL_NETWORK_GUARD`:
/// a guard waiting inside a tunnel is not held to its weapon's range from
/// where it sits, as other contained, immobile or spawn-weapon sources are
/// (`WeaponSet.cpp:736-740`), since it leaves by the tunnel nearest the
/// attacker.
pub fn is_able_to_attack_specific_object_as_tunnel_guard(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
    command_source: CommandSource,
) -> io::Result<bool> {
    able_to_attack_specific_object(list, ctx, source, victim, command_source, false, true)
}

fn able_to_attack_specific_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
    command_source: CommandSource,
    forced: bool,
    tunnel_guard: bool,
) -> io::Result<bool> {
    let (s, v) = (&list.objects[source], &list.objects[victim]);
    if s.effectively_dead
        || v.effectively_dead
        || s.status & OBJECT_STATUS_DESTROYED != 0
        || v.status & OBJECT_STATUS_DESTROYED != 0
        || source == victim
        || v.status & status_bit!("MASKED") != 0
        || (v.status & status_bit!("NO_ATTACK_FROM_AI") != 0 && command_source == CommandSource::Ai)
    {
        return Ok(false);
    }
    let thing = &ctx.things.templates[v.template];
    if kind_of!(thing, "UNATTACKABLE") {
        return Ok(false);
    }
    let same_owner_force_attack =
        forced && controlling_player(list, ctx, source) == controlling_player(list, ctx, victim);
    let forced_on_disguise =
        forced && kind_of!(thing, "DISGUISER") && v.status & status_bit!("DISGUISED") != 0;
    let stealth_prevents = s.status & status_bit!("IGNORING_STEALTH") == 0
        && !same_owner_force_attack
        && !forced_on_disguise;
    if stealth_prevents
        && v.status & OBJECT_STATUS_STEALTHED != 0
        && v.status & status_bit!("DETECTED") == 0
    {
        if !kind_of!(thing, "DISGUISER") {
            return Ok(false);
        }
        if !disguised_player_is_enemy(list, ctx, source, victim) {
            return Ok(false);
        }
    }
    if command_source == CommandSource::Player {
        let relation = relationship(list, ctx, source, victim);
        if relation != Relationship::Enemies
            && !(kind_of!(thing, "MINE") && relation != Relationship::Allies)
            && (v.script_status & crate::properties::OBJECT_STATUS_SCRIPT_TARGETABLE == 0
                || relation == Relationship::Allies)
        {
            return Ok(false);
        }
    }
    if let Some(container) = v.contained_by {
        if crate::contain::encloses(list, ctx, container, victim) {
            return Ok(false);
        }
    }
    Ok(
        able_to_use_weapon_against_as(list, ctx, source, victim, tunnel_guard)?
            != CanAttack::InvalidShot,
    )
}

/// `WeaponSet::getAbleToAttackSpecificObject`'s disguised branch and
/// `PartitionFilterStealthedAndUndetected::allow`'s: a stealthed,
/// undetected `DISGUISER` is attackable when its disguise's controlling
/// player's default team is the source's enemy. `StealthUpdate::isDisguised`
/// is whether it has a template to look like (`m_disguiseAsTemplate`), not
/// `m_disguised`: a look still being taken on already counts, and one being
/// dropped no longer does. An object with no `StealthUpdate`, one with no
/// such template, or a disguise index no player has (the original's null
/// `getNthPlayer`) counts as attackable.
fn disguised_player_is_enemy(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
) -> bool {
    let Some((template, index)) = list.objects[victim]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Stealth {
                disguise_as_template,
                disguise_as_player_index,
                ..
            } => Some((disguise_as_template, disguise_as_player_index)),
            _ => None,
        })
    else {
        return true;
    };
    if template.is_none() {
        return true;
    }
    let Ok(index) = usize::try_from(index) else {
        return true;
    };
    if index >= ctx.players.players.len() {
        return true;
    }
    let source_player = controlling_player(list, ctx, source);
    relationship_to_default_team(ctx, source_player, index) == Relationship::Enemies
}

/// `getVictimAntiMask`.
pub(super) fn victim_anti_mask(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    victim: usize,
) -> u32 {
    let v = &list.objects[victim];
    let thing = &ctx.things.templates[v.template];
    if kind_of!(thing, "SMALL_MISSILE") {
        WEAPON_ANTI_SMALL_MISSILE
    } else if kind_of!(thing, "BALLISTIC_MISSILE") {
        WEAPON_ANTI_BALLISTIC_MISSILE
    } else if kind_of!(thing, "PROJECTILE") {
        WEAPON_ANTI_PROJECTILE
    } else if kind_of!(thing, "MINE") || kind_of!(thing, "DEMOTRAP") {
        WEAPON_ANTI_MINE | WEAPON_ANTI_GROUND
    } else if v.status & OBJECT_STATUS_AIRBORNE_TARGET != 0 {
        if kind_of!(thing, "VEHICLE") {
            WEAPON_ANTI_AIRBORNE_VEHICLE
        } else if kind_of!(thing, "INFANTRY") {
            WEAPON_ANTI_AIRBORNE_INFANTRY
        } else if kind_of!(thing, "PARACHUTE") {
            WEAPON_ANTI_PARACHUTE
        } else {
            0
        }
    } else {
        WEAPON_ANTI_GROUND
    }
}

/// `CanAttackResult` as far as the port needs it: a weapon set can hit
/// now, only after moving, or not at all.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CanAttack {
    Possible,
    AfterMoving,
    InvalidShot,
}

/// The full `CanAttackResult` of `WeaponSet::getAbleToUseWeaponAgainstTarget`,
/// which its spawner branch needs: there a slave must be `Possible` now,
/// not only after moving. Only the current weapon (`m_weapons[m_curWeapon]`,
/// `ea-WeaponSet.cpp:645-677`) is tested for range: a weapon lock, such as
/// an assisting Patriot's on its assist weapon, makes that slot the one
/// tested. A weapon set whose damage weapons can hit with one that
/// estimates damage; else a passenger allowed to fire who can; else a
/// spawner any of whose slaves can.
fn able_to_use_weapon_against(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
) -> io::Result<CanAttack> {
    able_to_use_weapon_against_as(list, ctx, source, victim, false)
}

/// [`able_to_use_weapon_against`], or as `ATTACK_TUNNEL_NETWORK_GUARD`,
/// which skips the range test for a source that cannot close in.
fn able_to_use_weapon_against_as(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
    tunnel_guard: bool,
) -> io::Result<CanAttack> {
    let anti = victim_anti_mask(list, ctx, victim);
    let weapons = current_weapons(list, ctx, source);
    let total_anti = weapons.iter().flatten().fold(0, |m, w| m | w.anti_mask);
    let o = &list.objects[source];
    let thing = &ctx.things.templates[o.template];
    let mut within_range = false;
    if let Some(weapon) = weapons.get(o.weapon_set.current).copied().flatten() {
        if total_anti & anti != 0 {
            // A rider of an enclosing garrison is tested as if at the free
            // fire point closest to the victim; with none free, as never
            // in range.
            let enclosing_garrison = o.contained_by.filter(|&container| {
                matches!(
                    crate::contain::contain_module_data(list, ctx, container),
                    Some(ModuleData::GarrisonContain(d)) if d.is_enclosing_container
                )
            });
            within_range = match enclosing_garrison {
                Some(container) => {
                    let target = list.objects[victim].position;
                    match crate::contain::calc_best_garrison_position(list, ctx, container, target)
                    {
                        Some(goal) => {
                            is_within_attack_range_from(list, ctx, source, goal, victim, weapon)?
                        }
                        None => false,
                    }
                }
                None => is_within_attack_range(list, ctx, source, victim, weapon)?,
            };
        }
        if !within_range
            && !tunnel_guard
            && (kind_of!(thing, "IMMOBILE")
                || kind_of!(thing, "SPAWNS_ARE_THE_WEAPONS")
                || o.contained_by.is_some())
        {
            return Ok(CanAttack::InvalidShot);
        }
    }
    let ok = if within_range {
        CanAttack::Possible
    } else {
        CanAttack::AfterMoving
    };
    if weapons.iter().flatten().any(|w| is_damage_weapon(w)) {
        if total_anti & anti == 0 {
            return Ok(CanAttack::InvalidShot);
        }
        let limited = |w: &&WeaponTemplate| is_pitch_limited(w);
        if weapons.iter().flatten().any(limited) {
            let mut any = false;
            for weapon in weapons.iter().flatten() {
                if is_within_target_pitch(list, source, victim, weapon)? {
                    any = true;
                    break;
                }
            }
            if !any {
                return Ok(CanAttack::InvalidShot);
            }
        }
        // A locked weapon is the only one checked; otherwise every slot,
        // tertiary first (`ea-WeaponSet.cpp:706-720`). No caller here
        // names a specific slot.
        let current = o.weapon_set.current;
        let slots = if o.weapon_set.lock == crate::weapon::WeaponLock::NotLocked {
            0..weapons.len()
        } else {
            current..current + 1
        };
        for slot in slots.rev() {
            let Some(weapon) = weapons[slot] else {
                continue;
            };
            if estimate_weapon_damage_in_slot(list, ctx, source, victim, weapon, slot)? != 0.0 {
                // A hero's kill-pilot weapon counts only once it is the
                // current weapon, in its sniping mode: Jarmen Kell gets no
                // targeting of vehicles while his primary weapon is current
                // (`ea-WeaponSet.cpp:729-733`).
                if DAMAGE_TYPE_NAMES[weapon.damage_type] == "KILL_PILOT"
                    && kind_of!(thing, "HERO")
                    && current == 0
                {
                    continue;
                }
                return Ok(ok);
            }
        }
    }
    if let Some(riders) = contained(list, ctx, source) {
        if !riders.is_empty() && is_passenger_allowed_to_fire(list, ctx, source, None)? {
            for &rider in riders {
                if is_able_to_attack(list, ctx, rider)? {
                    let result = able_to_use_weapon_against(list, ctx, rider, victim)?;
                    if result != CanAttack::InvalidShot {
                        return Ok(result);
                    }
                }
            }
        }
    }
    if let Some(spawn) = list.objects[source]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn),
            _ => None,
        })
    {
        if can_any_slaves_use_weapon_against(list, ctx, spawn, victim)? {
            // The original norks an immobile weapon-spawner's after-moving
            // result to possible once a slave can hit.
            if ok == CanAttack::AfterMoving
                && kind_of!(thing, "IMMOBILE")
                && kind_of!(thing, "SPAWNS_ARE_THE_WEAPONS")
            {
                return Ok(CanAttack::Possible);
            }
            return Ok(ok);
        }
    }
    Ok(CanAttack::InvalidShot)
}

/// `WeaponSet::getAbleToUseWeaponAgainstTarget` with no victim, as
/// `AIGroup::groupAttackPosition` asks it of a garrison's riders: whether
/// the source may fire at a ground position now, only after moving, or not
/// at all (`reference/ea-WeaponSet.cpp:574-760`). The target counts as
/// ground (`WEAPON_ANTI_GROUND`); only the current weapon's range is
/// tested, a rider of an enclosing garrison as if at the free fire point
/// closest to the position; and with a damage weapon that can hit the
/// ground the attack is possible without any damage estimate. Otherwise a
/// passenger allowed to fire, then a slave, decides as in the object form.
pub fn is_able_to_use_weapon_against_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    pos: [f32; 3],
) -> io::Result<bool> {
    Ok(able_to_use_weapon_against_position(list, ctx, source, pos)? != CanAttack::InvalidShot)
}

fn able_to_use_weapon_against_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    pos: [f32; 3],
) -> io::Result<CanAttack> {
    let anti = WEAPON_ANTI_GROUND;
    let weapons = current_weapons(list, ctx, source);
    let total_anti = weapons.iter().flatten().fold(0, |m, w| m | w.anti_mask);
    let o = &list.objects[source];
    let thing = &ctx.things.templates[o.template];
    let mut within_range = false;
    if let Some(weapon) = weapons.get(o.weapon_set.current).copied().flatten() {
        if total_anti & anti != 0 {
            let enclosing_garrison = o.contained_by.filter(|&container| {
                matches!(
                    crate::contain::contain_module_data(list, ctx, container),
                    Some(ModuleData::GarrisonContain(d)) if d.is_enclosing_container
                )
            });
            within_range = match enclosing_garrison {
                Some(container) => {
                    match crate::contain::calc_best_garrison_position(list, ctx, container, pos) {
                        Some(goal) => is_within_attack_range_from_to_position(
                            list, ctx, source, goal, pos, weapon,
                        )?,
                        None => false,
                    }
                }
                None => super::attack::is_within_attack_range_at(list, ctx, source, pos, weapon)?,
            };
        }
        if !within_range
            && (kind_of!(thing, "IMMOBILE")
                || kind_of!(thing, "SPAWNS_ARE_THE_WEAPONS")
                || o.contained_by.is_some())
        {
            return Ok(CanAttack::InvalidShot);
        }
    }
    let ok = if within_range {
        CanAttack::Possible
    } else {
        CanAttack::AfterMoving
    };
    if weapons.iter().flatten().any(|w| is_damage_weapon(w)) {
        // Past the anti-mask test a force-fire at a position is possible.
        return Ok(if total_anti & anti == 0 {
            CanAttack::InvalidShot
        } else {
            ok
        });
    }
    if let Some(riders) = contained(list, ctx, source) {
        if !riders.is_empty() && is_passenger_allowed_to_fire(list, ctx, source, None)? {
            for &rider in riders {
                if is_able_to_attack(list, ctx, rider)? {
                    let result = able_to_use_weapon_against_position(list, ctx, rider, pos)?;
                    if result != CanAttack::InvalidShot {
                        return Ok(result);
                    }
                }
            }
        }
    }
    if let Some(spawn) = list.objects[source]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn),
            _ => None,
        })
    {
        // `getCanAnySlavesUseWeaponAgainstTarget`: the first slave that can
        // attack now or after moving decides; only possible passes.
        let mut slaves_can = false;
        for &id in &spawn.spawn_ids {
            if let Some(slave) = list.find(id) {
                match able_to_use_weapon_against_position(list, ctx, slave, pos)? {
                    CanAttack::Possible => {
                        slaves_can = true;
                        break;
                    }
                    CanAttack::AfterMoving => break,
                    CanAttack::InvalidShot => {}
                }
            }
        }
        if slaves_can {
            if ok == CanAttack::AfterMoving
                && kind_of!(thing, "IMMOBILE")
                && kind_of!(thing, "SPAWNS_ARE_THE_WEAPONS")
            {
                return Ok(CanAttack::Possible);
            }
            return Ok(ok);
        }
    }
    Ok(CanAttack::InvalidShot)
}

/// `Weapon::isSourceObjectWithGoalPositionWithinAttackRange` at a position:
/// the distance from the goal to the position, less the source's bounding
/// circle, between the minimum and the range.
fn is_within_attack_range_from_to_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    goal: [f32; 3],
    target: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<bool> {
    let dx = target[0] - goal[0];
    let dy = target[1] - goal[1];
    let actual = dx * dx + dy * dy;
    let total = bounding_circle_radius(&list.objects[source].geometry);
    let mut dist_sqr = actual;
    if total > 0.0 {
        let shrunken = actual.sqrt() - total;
        dist_sqr = if shrunken <= 0.0 {
            0.0
        } else {
            shrunken * shrunken
        };
    }
    let bonus = compute_bonus(list, ctx, source, weapon)?;
    let range = attack_range(weapon, &bonus);
    let minimum = (weapon.minimum_attack_range - RANGE_UNDERSIZE).max(0.0);
    Ok(dist_sqr >= minimum * minimum && dist_sqr <= range * range)
}

/// `Weapon::isPitchLimited`.
pub(super) fn is_pitch_limited(weapon: &WeaponTemplate) -> bool {
    weapon.min_target_pitch > -PI || weapon.max_target_pitch < PI
}

/// `Weapon::isWithinTargetPitch`: always for a contact or unlimited weapon
/// or a small height difference; otherwise any overlap of the weapon's
/// pitches and those of the victim's top and bottom from the source's center
/// (`GeometryInfo::calcPitches`).
pub(super) fn is_within_target_pitch(
    list: &ObjectList,
    source: usize,
    victim: usize,
    weapon: &WeaponTemplate,
) -> io::Result<bool> {
    const ACCEPTABLE_DZ: f32 = 10.0;
    let dz = list.objects[victim].position[2] - list.objects[source].position[2];
    if is_contact_weapon(weapon) || !is_pitch_limited(weapon) || dz.abs() < ACCEPTABLE_DZ {
        return Ok(true);
    }
    let (s, v) = (&list.objects[source], &list.objects[victim]);
    let center_above = if GEOMETRY_NAMES[s.geometry.geometry_type] == "SPHERE" {
        0.0
    } else {
        s.geometry.height * 0.5
    };
    let z = s.position[2] + center_above;
    let (dx, dy) = (v.position[0] - s.position[0], v.position[1] - s.position[1]);
    let dxy = (dx * dx + dy * dy).sqrt();
    let (above, below) = if GEOMETRY_NAMES[v.geometry.geometry_type] == "SPHERE" {
        (v.geometry.major_radius, v.geometry.major_radius)
    } else {
        (v.geometry.height, 0.0)
    };
    let atan2 = |y: f32, x: f32| iron_dunes_core::fast_math::x87_atan2(y, x);
    let (lo, hi) = (weapon.min_target_pitch, weapon.max_target_pitch);
    // Both pitches are pure, so the max pitch is only computed when the min
    // pitch alone does not settle the answer.
    let min_pitch = atan2(v.position[2] - below - z, dxy);
    if min_pitch >= lo && min_pitch <= hi {
        return Ok(true);
    }
    let max_pitch = atan2(v.position[2] + above - z, dxy);
    Ok((max_pitch >= lo && max_pitch <= hi) || (min_pitch <= lo && max_pitch >= hi))
}

/// `Weapon::getStatus`, read without storing its lazy status update: the
/// pre-attack delay first, then ready or out of ammo once its time has come,
/// and otherwise the status it already has.
fn estimate_weapon_status(weapon: &Weapon, now: u32) -> WeaponStatus {
    if now < weapon.pre_attack_finished_frame {
        return WeaponStatus::PreAttack;
    }
    if now >= weapon.when_we_can_fire_again {
        return if weapon.ammo_in_clip > 0 {
            WeaponStatus::ReadyToFire
        } else {
            WeaponStatus::OutOfAmmo
        };
    }
    weapon.status
}

/// `Weapon::estimateWeaponDamage` for the live weapon in a weapon-set slot,
/// falling back to `WeaponTemplate::estimateWeaponTemplateDamage` for a
/// module weapon with no matching slot. A weapon out of ammo that does not
/// reload its clip automatically does no damage.
pub(super) fn estimate_weapon_damage_in_slot(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
    weapon: &WeaponTemplate,
    slot: usize,
) -> io::Result<f32> {
    let live = list.objects[source]
        .weapon_set
        .weapons
        .get(slot)
        .and_then(|weapon| weapon.as_ref())
        .filter(|live| live.template == weapon.name_key);
    if let Some(live) = live {
        if estimate_weapon_status(live, ctx.frame) == WeaponStatus::OutOfAmmo
            && WEAPON_RELOAD_NAMES[weapon.reload_type] != "YES"
        {
            return Ok(0.0);
        }
    }
    estimate_weapon_template_damage(list, ctx, source, victim, weapon)
}

/// `Weapon::estimateWeaponDamage`: no damage from a live weapon that is out
/// of ammo and does not auto-reload, then the template's estimate.
pub fn estimate_weapon_damage(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
    weapon: &WeaponTemplate,
) -> io::Result<f32> {
    let slot = list.objects[source]
        .weapon_set
        .weapons
        .iter()
        .position(|live| {
            live.as_ref()
                .is_some_and(|live| live.template == weapon.name_key)
        });
    match slot {
        Some(slot) => estimate_weapon_damage_in_slot(list, ctx, source, victim, weapon, slot),
        None => estimate_weapon_template_damage(list, ctx, source, victim, weapon),
    }
}

/// `WeaponTemplate::estimateWeaponTemplateDamage`.
fn estimate_weapon_template_damage(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
    weapon: &WeaponTemplate,
) -> io::Result<f32> {
    let bonus = compute_bonus(list, ctx, source, weapon)?;
    let amount = weapon.primary_damage * bonus[BONUS_DAMAGE];
    let thing = &ctx.things.templates[list.objects[victim].template];
    let damage = DAMAGE_TYPE_NAMES[weapon.damage_type];
    if kind_of!(thing, "SHRUBBERY") {
        let burned = DEATH_NAMES[weapon.death_type] == "BURNED";
        return Ok(if burned { 1.0 } else { 0.0 });
    }
    // The victim's riders matter only to these two tests, so the contain
    // module is looked up only when one of them can pass.
    let structure_sniper = kind_of!(thing, "STRUCTURE") && damage == "SNIPER";
    let clears_garrisons = damage == "SURRENDER" || weapon.allow_attack_garrisoned_bldgs;
    if structure_sniper || clears_garrisons {
        let riders = contained(list, ctx, victim);
        if structure_sniper && riders.is_some_and(|riders| riders.is_empty()) {
            return Ok(0.0);
        }
        if clears_garrisons
            && riders.is_some_and(|riders| !riders.is_empty())
            && is_garrisonable(list, ctx, victim)
            && !is_immune_to_clear_building_attacks(list, ctx, victim)
        {
            // A nonzero value so surrender and clear-building weapons can
            // target an occupied garrison, however little they would do.
            return Ok(1.0);
        }
    }
    if damage == "DISARM" {
        let target =
            kind_of!(thing, "MINE") || kind_of!(thing, "BOOBY_TRAP") || kind_of!(thing, "DEMOTRAP");
        return Ok(if target { 1.0 } else { 0.0 });
    }
    if damage == "DEPLOY" && list.objects[victim].status & OBJECT_STATUS_AIRBORNE_TARGET == 0 {
        return Ok(1.0);
    }
    crate::body::estimate_damage(list, ctx, victim, weapon.damage_type, amount)
}

/// `ContainModuleInterface::isImmuneToClearBuildingAttacks`: only a
/// `GarrisonContain` can be vulnerable; the base container and the other
/// specializations are immune.
fn is_immune_to_clear_building_attacks(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    match contain_module_data(list, ctx, object) {
        Some(ModuleData::GarrisonContain(d)) => d.immune_to_clear_building_attacks,
        _ => true,
    }
}

/// `PartitionFilterFreeOfFog`: the object's shrouded status for the
/// searcher's player is `OBJECTSHROUD_CLEAR`, every cell it is on clear;
/// one partly in fog is rejected.
fn is_clear_of_fog(list: &ObjectList, ctx: &NewObjectContext<'_>, me: usize, other: usize) -> bool {
    crate::partition::is_clear_for(list, ctx, me, other)
}

/// `PartitionFilterInsignificantBuildings(true, false)`, inverted: a
/// structure of no faction, unless a garrison holds someone.
pub(crate) fn is_insignificant_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    other: usize,
) -> bool {
    let thing = &ctx.things.templates[list.objects[other].template];
    if !kind_of!(thing, "STRUCTURE")
        || FACTION_STRUCTURES
            .iter()
            .any(|kind| is_kind_of(thing, kind))
    {
        return false;
    }
    contained(list, ctx, other)
        .is_some_and(|riders| !is_garrisonable(list, ctx, other) || riders.is_empty())
}

/// `PartitionFilterStealthedAndUndetected(me, false)`: what the filter
/// hides is rejected ([`super::stealthed_and_undetected`]). Only a
/// `GarrisonContain` has an apparent controlling player (`OpenContain`'s is
/// NULL), so a transport or a bike is never hidden by its riders.
pub(crate) fn allow_stealthed_and_undetected(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    other: usize,
) -> io::Result<bool> {
    Ok(!super::stealthed_and_undetected(list, ctx, me, other)?)
}

/// `PartitionFilterLiveMapEnemies`.
fn live_map_enemy(list: &ObjectList, ctx: &NewObjectContext<'_>, me: usize, other: usize) -> bool {
    let o = &list.objects[other];
    !o.effectively_dead
        && o.off_map == list.objects[me].off_map
        && relationship(list, ctx, me, other) == Relationship::Enemies
}

/// `PartitionFilterRejectBuildings::allow` ([`crate::ai::rejects_building`]).
fn allow_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    other: usize,
) -> io::Result<bool> {
    Ok(!crate::ai::rejects_building(list, ctx, me, other)?)
}

/// The riders in the object's contain module, if it has one: transports,
/// garrisons and overlords hold them (a garrison's own state wraps its
/// `OpenContain`).
fn contained<'a>(
    list: &'a ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<&'a [usize]> {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules.iter().find_map(|m| match m.kind {
        ModuleKind::Behavior(i) if nuggets[i].is_contain() => match &m.state {
            ModuleState::Overlord(c) | ModuleState::Transport(c) => Some(c.contained.as_slice()),
            ModuleState::Garrison(state) => Some(state.contain.contained.as_slice()),
            _ => Some(&[][..]),
        },
        _ => None,
    })
}

/// `SpawnBehavior::canAnySlavesAttack`: any slave the spawner still lists
/// that is itself able to attack.
fn can_any_slaves_attack(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    spawn: &crate::spawn::Spawn,
) -> io::Result<bool> {
    for &id in &spawn.spawn_ids {
        if let Some(slave) = list.find(id) {
            if is_able_to_attack(list, ctx, slave)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `SpawnBehavior::getCanAnySlavesUseWeaponAgainstTarget` as
/// `WeaponSet::getAbleToUseWeaponAgainstTarget` consults it: the first live
/// slave whose own weapon-against-target query is possible now or after
/// moving decides, and only `ATTACKRESULT_POSSIBLE` passes. Unlike
/// `canAnySlavesAttack` the slaves are not gated on `isAbleToAttack`.
fn can_any_slaves_use_weapon_against(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    spawn: &crate::spawn::Spawn,
    victim: usize,
) -> io::Result<bool> {
    for &id in &spawn.spawn_ids {
        if let Some(slave) = list.find(id) {
            match able_to_use_weapon_against(list, ctx, slave, victim)? {
                CanAttack::Possible => return Ok(true),
                CanAttack::AfterMoving => return Ok(false),
                CanAttack::InvalidShot => {}
            }
        }
    }
    Ok(false)
}

/// `Object::isAbleToAttack`.
pub fn is_able_to_attack(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<bool> {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_NO_ATTACK != 0 {
        return Ok(false);
    }
    if let Some(container) = o.contained_by {
        if !is_passenger_allowed_to_fire(list, ctx, container, Some(object))? {
            return Ok(false);
        }
    }
    if o.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0
        || o.disabled_mask & DISABLED_SUBDUED != 0
    {
        return Ok(false);
    }
    let thing = &ctx.things.templates[o.template];
    if kind_of!(thing, "PORTABLE_STRUCTURE") || kind_of!(thing, "SPAWNS_ARE_THE_WEAPONS") {
        if o.disabled_mask & (DISABLED_HACKED | DISABLED_EMP) != 0 {
            return Ok(false);
        }
        // A stinger soldier is disabled with its site: the first slaved
        // update is the one looked at, and an invalid or missing slaver
        // falls through.
        if kind_of!(thing, "INFANTRY") {
            let slaver = o.modules.iter().find_map(|m| match m.state {
                ModuleState::Slaved { slaver, .. }
                | ModuleState::MobMemberSlaved { slaver, .. } => Some(slaver),
                _ => None,
            });
            if let Some(slaver) = slaver.and_then(|id| list.find(id)) {
                if list.objects[slaver].disabled_mask & DISABLED_SUBDUED != 0 {
                    return Ok(false);
                }
            }
        }
    }
    let can_attack_kind = kind_of!(thing, "CAN_ATTACK");
    let ai_module = o.modules.iter().position(|m| {
        matches!(m.state, ModuleState::Ai(_)) && matches!(m.kind, ModuleKind::Behavior(_))
    });
    let weapons = current_weapons(list, ctx, object);
    let in_slot = |slot: usize| weapons[slot].is_some();
    if let (Some(module), false) = (ai_module, can_attack_kind) {
        let state = ai(list, object, module);
        let data = module_data(list, ctx, object, module).and_then(ModuleData::ai_update);
        let data = data.expect("AI module data");
        let (mut any_enabled, mut any_weapon) = (false, false);
        for slot in (0..weapons.len()).filter(|&slot| in_slot(slot)) {
            any_weapon = true;
            let turret = data.turrets.iter().position(|t| {
                t.as_ref()
                    .is_some_and(|t| t.weapon_slots & (1 << slot) != 0)
            });
            let enabled = turret.is_none_or(|t| {
                state.turrets[t]
                    .as_ref()
                    .is_some_and(|turret| turret.enabled)
            });
            if enabled {
                any_enabled = true;
                break;
            }
        }
        if any_weapon && !any_enabled {
            return Ok(false);
        }
    }
    if can_attack_kind || o.status & OBJECT_STATUS_CAN_ATTACK != 0 {
        return Ok(true);
    }
    if contained(list, ctx, object).is_some_and(|riders| !riders.is_empty())
        && is_passenger_allowed_to_fire(list, ctx, object, None)?
    {
        return Ok(true);
    }
    if ai_module.is_some() && (0..weapons.len()).any(in_slot) {
        return Ok(true);
    }
    if let Some(spawn) = list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn),
            _ => None,
        })
    {
        if can_any_slaves_attack(list, ctx, spawn)? {
            return Ok(true);
        }
    }
    Ok(thing.enter_guard)
}

#[cfg(test)]
mod tests {
    use super::best_by_priority;

    #[test]
    fn priority_outweighs_distance_until_the_distance_counts() {
        // A hundred units cost a point: the far target's 5 is worth 4.
        let scored = [(1, 3, 100.0), (2, 5, 10_000.0)];
        assert_eq!(best_by_priority(&scored, 100.0), Some(2));
        // At 300 units it is worth 2, less than the near one's 3.
        let scored = [(1, 3, 100.0), (2, 5, 90_000.0)];
        assert_eq!(best_by_priority(&scored, 100.0), Some(1));
        // Equal after distance: the higher priority, though farther.
        let scored = [(1, 2, 100.0), (2, 3, 10_000.0)];
        assert_eq!(best_by_priority(&scored, 100.0), Some(2));
        // Equal in everything: the nearer, which comes first.
        let scored = [(1, 2, 100.0), (2, 2, 400.0)];
        assert_eq!(best_by_priority(&scored, 100.0), Some(1));
        assert_eq!(best_by_priority(&[], 100.0), None);
    }
}
