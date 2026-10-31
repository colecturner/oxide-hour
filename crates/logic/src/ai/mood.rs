// Based on EA's AIUpdate.cpp, AI.cpp, PartitionManager.cpp and Object.cpp;
// see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIUpdateInterface::getNextMoodTarget` and `AI::findClosestEnemy`: what
//! a unit looks for around it when it is free to acquire a target. An
//! enemy that passes the cheap filters has to be judged by the attack
//! filters, whose weapon sets, line of sight and fog are not ported, and
//! attacking it is not either.

use super::{ai, ai_mut, unsupported, OBJECT_STATUS_IS_USING_ABILITY, OBJECT_STATUS_SOLD};
use super::{AAS_IDLE, AI_SLEEP, OBJECT_STATUS_STEALTHED};
use crate::contain::{is_passenger_allowed_to_fire, relationship};
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{ModuleKind, ModuleState};
use crate::object::{
    find_weapon_template_set, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{closest_object, relationship_to_default_team};
use crate::player::{PlayerType, Relationship};
use crate::upgrade::{controlling_player, module_data};
use crate::weapon::{compute_bonus, BONUS_RANGE};
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::weapon::WeaponTemplate;
use std::io;

/// `AAS_Idle_Stealthed` and `AAS_Idle_Attack_Buildings`.
const AAS_IDLE_STEALTHED: u32 = 0x02;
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
const DISABLED_SUBDUED: u32 = 1 << 10;
/// `ATTACK_RANGE_FUDGE`.
const ATTACK_RANGE_FUDGE: f32 = 1.05;

/// `getNextMoodTarget(TRUE, calledDuringIdle)`: nothing for the dead,
/// those using an ability, or modules that do not acquire enemies while
/// idle; a stealthed idle unit only if it may. No team targets anything
/// as a game starts and no unit is attacking yet. Before the next mood
/// check, nothing; at it, the check after is set, with a random offset
/// the first time, and the closest enemy in the mood's range is looked
/// for. A passive computer unit looks only at whoever last damaged it.
pub(crate) fn next_mood_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    called_during_idle: bool,
) -> io::Result<()> {
    let o = &list.objects[object];
    if o.effectively_dead || o.status & OBJECT_STATUS_IS_USING_ABILITY != 0 {
        return Ok(());
    }
    let data = module_data(list, ctx, object, module).and_then(ModuleData::ai_update);
    let data = data.expect("AI module data");
    let (acquire, check_rate) = (
        data.auto_acquire_enemies_when_idle,
        data.mood_attack_check_rate as i32,
    );
    if called_during_idle && acquire & AAS_IDLE == 0 {
        return Ok(());
    }
    if called_during_idle
        && o.status & OBJECT_STATUS_STEALTHED != 0
        && acquire & AAS_IDLE_STEALTHED == 0
    {
        if o.contained_by.is_none() {
            return Ok(());
        }
        if !is_passenger_allowed_to_fire(list, ctx, o.contained_by.expect("contained"), None)? {
            return Ok(());
        }
    }
    let now = ctx.frame;
    let state = ai_mut(list, object, module);
    if now < state.next_mood_check_time {
        return Ok(());
    }
    let mut next = now.wrapping_add_signed(check_rate);
    if state.randomly_offset_mood_check {
        let half_rate = check_rate >> 1;
        next = next.wrapping_add_signed(ctx.random.inclusive_i32(-half_rate, half_rate));
        state.randomly_offset_mood_check = false;
    }
    state.next_mood_check_time = next;

    let mut range = mood_vision_range(list, ctx, object, module)?;
    if range <= 0.0 {
        return Ok(());
    }
    if let Some(container) = list.objects[object].contained_by {
        range += bounding_circle_radius(&list.objects[container].geometry);
    }
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type == PlayerType::Human;
    if !is_human && ai(list, object, module).attitude == AI_PASSIVE {
        let o = &list.objects[object];
        let Some(ModuleState::ActiveBody(body)) = o.body.map(|m| &o.modules[m].state) else {
            return Ok(());
        };
        if DAMAGE_TYPE_NAMES[body.last_damage_type] != "HEALING" {
            if list.find(body.last_damage_source).is_some() {
                return Err(unsupported(
                    "a passive unit attacking whoever damaged it is not ported",
                ));
            }
            return Ok(());
        }
    }
    let attack_buildings = acquire & AAS_IDLE_ATTACK_BUILDINGS != 0;
    if find_closest_enemy(list, ctx, object, range, attack_buildings)?.is_some() {
        return Err(unsupported("attacking a mood target is not ported"));
    }
    Ok(())
}

/// `AI::getAdjustedVisionRangeForObject` with `AI_VISIONFACTOR_OWNERTYPE`
/// and `AI_VISIONFACTOR_MOOD`.
fn mood_vision_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<f32> {
    let o = &list.objects[object];
    if o.contained_by.is_some() {
        return largest_weapon_range(list, ctx, object);
    }
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type == PlayerType::Human;
    let data = ctx.ai_data;
    if is_human {
        return Ok(o.vision_range * data.guard_outer_modifier_human);
    }
    let range = o.vision_range * data.guard_outer_modifier_ai;
    Ok(match ai(list, object, module).attitude {
        AI_SLEEP => 0.0,
        AI_ALERT => range * data.alert_range_modifier,
        AI_AGGRESSIVE => range * data.aggressive_range_modifier,
        _ => range,
    })
}

/// The templates of the weapons in the object's current weapon set, by
/// slot. A weapon's own state is not needed to see what it can reach.
fn current_weapons<'a>(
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

/// `Object::getLargestWeaponRange`, with `WeaponTemplate::getAttackRange`'s
/// fudge for pathfinding roundoff; -1 without a weapon.
fn largest_weapon_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<f32> {
    let mut largest = -1.0;
    for weapon in current_weapons(list, ctx, object).into_iter().flatten() {
        let bonus = compute_bonus(list, ctx, object, weapon)?;
        let range = weapon.attack_range * bonus[BONUS_RANGE] * ATTACK_RANGE_FUDGE;
        if range > largest {
            largest = range;
        }
    }
    Ok(largest)
}

/// `AI::findClosestEnemy` with `CAN_ATTACK`: nothing if the unit cannot
/// attack; otherwise the filters in order. Past the live enemies on the
/// same side of the map's edge and the buildings it does not acquire,
/// the rest are not ported.
fn find_closest_enemy(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    range: f32,
    attack_buildings: bool,
) -> io::Result<Option<usize>> {
    if !is_able_to_attack(list, ctx, object)? {
        return Ok(None);
    }
    closest_object(list, object, range, |other| {
        if !live_map_enemy(list, ctx, object, other)
            || (!attack_buildings && !allow_building(list, ctx, object, other)?)
        {
            return Ok(false);
        }
        Err(unsupported(
            "judging an enemy in mood range by the attack filters is not ported",
        ))
    })
}

/// `PartitionFilterLiveMapEnemies`.
fn live_map_enemy(list: &ObjectList, ctx: &NewObjectContext<'_>, me: usize, other: usize) -> bool {
    let o = &list.objects[other];
    !o.effectively_dead
        && o.off_map == list.objects[me].off_map
        && relationship(list, ctx, me, other) == Relationship::Enemies
}

/// `PartitionFilterRejectBuildings::allow`: anything but a structure; an
/// enemy's structure for a computer player, and for others a base defense
/// or a garrison that can attack. Only a garrison's occupants could hide
/// its controller, and no garrison is occupied yet.
fn allow_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    other: usize,
) -> io::Result<bool> {
    let thing = &ctx.things.templates[list.objects[other].template];
    if !is_kind_of(thing, "STRUCTURE") {
        return Ok(true);
    }
    let mine = controlling_player(list, ctx, me);
    let theirs = controlling_player(list, ctx, other);
    if relationship_to_default_team(ctx, mine, theirs) != Relationship::Enemies {
        return Ok(false);
    }
    if ctx.players.players[mine].player_type == PlayerType::Computer
        || is_kind_of(thing, "FS_BASE_DEFENSE")
    {
        return Ok(true);
    }
    Ok(contain_count(list, ctx, other).is_some() && is_able_to_attack(list, ctx, other)?)
}

/// The riders in the object's contain module, if it has one: only
/// transports hold any yet.
fn contain_count(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<usize> {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules.iter().find_map(|m| match m.kind {
        ModuleKind::Behavior(i) if nuggets[i].name.ends_with(b"Contain") => match &m.state {
            ModuleState::Overlord(c) | ModuleState::Transport(c) => Some(c.contained.len()),
            _ => Some(0),
        },
        _ => None,
    })
}

/// `Object::isAbleToAttack`. A slave's disabling is not ported.
pub(crate) fn is_able_to_attack(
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
    if (is_kind_of(thing, "PORTABLE_STRUCTURE") || is_kind_of(thing, "SPAWNS_ARE_THE_WEAPONS"))
        && o.disabled_mask & (DISABLED_HACKED | DISABLED_EMP) != 0
    {
        return Ok(false);
    }
    let can_attack_kind = is_kind_of(thing, "CAN_ATTACK");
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
    if contain_count(list, ctx, object).is_some_and(|riders| riders > 0)
        && is_passenger_allowed_to_fire(list, ctx, object, None)?
    {
        return Ok(true);
    }
    if ai_module.is_some() && (0..weapons.len()).any(in_slot) {
        return Ok(true);
    }
    if thing
        .behavior_modules
        .iter()
        .any(|b| b.name == b"SpawnBehavior")
    {
        return Err(unsupported(
            "whether a unit's slaves can attack is not ported",
        ));
    }
    Ok(thing.enter_guard)
}
