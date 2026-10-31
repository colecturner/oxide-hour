//! `AIAttackState` (AIStates.cpp) with its `AttackStateMachine`, attacking
//! an object: the weapon chosen each frame by `WeaponSet`, the aim and the
//! shot. A unit out of range goes after its victim, and a weapon on a
//! turret or fired from inside a container aims its own way, which are
//! not ported. `addTargeter` only matters to a jet, whose attackers miss
//! after it has attacked, and the `FiringTracker`'s continuous fire is not
//! kept.

use super::mood::{
    current_weapons, estimate_weapon_damage, eyes, is_able_to_attack,
    is_able_to_attack_specific_object, is_pitch_limited, is_within_attack_range,
    is_within_target_pitch, victim_anti_mask,
};
use super::moving::{enter_idle, exit_state_to_clear};
use super::{ai, ai_mut, template, unsupported, AI_SLEEP};
use crate::contain::relationship;
use crate::death::status_bit;
use crate::game_logic::is_kind_of;
use crate::module::{AiStateId, AttackStage, AttackState, CommandSource};
use crate::object::{find_weapon_template_set, NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use crate::pathfind::search::is_view_blocked_by_obstacle;
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::physics::is_doing_ground_movement;
use crate::player::{PlayerType, Relationship};
use crate::terrain::ground_height;
use crate::upgrade::{controlling_player, module_data};
use crate::weapon::{compute_bonus, fire_weapon_at_object, Weapon, WeaponStatus, BONUS_PRE_ATTACK};
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::GEOMETRY_NAMES;
use iron_dunes_data::weapon::{WeaponTemplate, WEAPON_RELOAD_NAMES};
use std::io;

/// A state's `StateReturnType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Continue,
    Success,
    Failure,
}

fn attack(list: &mut ObjectList, object: usize, module: usize) -> &mut AttackState {
    match &mut ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine")
        .state
    {
        AiStateId::Attack(state) => state,
        _ => unreachable!("an attack"),
    }
}

fn victim_of(list: &mut ObjectList, object: usize, module: usize) -> Option<usize> {
    let goal = attack(list, object, module).goal;
    list.find(goal)
}

/// `WeaponSet::updateWeaponSet`, looked at when the weapons are: the set
/// for the object's flags, its weapons loaded as it is first looked at.
fn update_weapon_set(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let set = find_weapon_template_set(thing, o.weapon_set_flags);
    if o.weapon_set.set == set && o.weapon_set.made {
        return;
    }
    let templates = current_weapons(list, ctx, object);
    let now = ctx.frame;
    let weapons = &mut list.objects[object].weapon_set;
    weapons.made = true;
    weapons.set = set;
    weapons.current = 0;
    weapons.weapons = templates.map(|t| t.map(|t| Weapon::loaded(t, now)));
}

/// `Object::isOutOfAmmo`: every weapon it has, if any, out.
fn is_out_of_ammo(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    update_weapon_set(list, ctx, object);
    let now = ctx.frame;
    list.objects[object]
        .weapon_set
        .weapons
        .iter_mut()
        .flatten()
        .all(|w| w.get_status(now) == WeaponStatus::OutOfAmmo)
}

/// `WeaponSet::chooseBestWeaponForTarget`, preferring the most damage,
/// the ready above the unready, and the primary on a tie. No weapon is
/// locked yet (only special powers lock one).
fn choose_best_weapon(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    victim: usize,
    source: CommandSource,
) -> io::Result<bool> {
    update_weapon_set(list, ctx, object);
    let templates = current_weapons(list, ctx, object);
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let set = o.weapon_set.set.map(|s| &thing.weapon_sets[s]);
    let anti = victim_anti_mask(list, ctx, victim);
    let now = ctx.frame;
    let (mut found, mut found_backup) = (false, false);
    let (mut best, mut best_backup) = (0.0f32, 0.0f32);
    let (mut decision, mut decision_backup) = (0, 0);
    for i in (0..3).rev() {
        let Some(template) = templates[i] else {
            continue;
        };
        if let Some(set) = set {
            if set.auto_choose_sources[i] & (1 << source as u32) == 0
                && set.auto_choose_sources[i] & CMD_DEFAULT_SWITCH_WEAPON == 0
            {
                continue;
            }
        }
        let status = {
            let weapon = list.objects[object].weapon_set.weapons[i].as_mut();
            weapon.expect("a weapon").get_status(now)
        };
        if status == WeaponStatus::OutOfAmmo && !reloads_automatically(template) {
            continue;
        }
        if template.anti_mask & anti == 0 {
            continue;
        }
        if is_pitch_limited(template) && !is_within_target_pitch(list, object, victim, template)? {
            continue;
        }
        let mut damage = estimate_weapon_damage(list, ctx, object, victim, template)?;
        let mut ready = status == WeaponStatus::ReadyToFire;
        if damage <= 0.0 && DAMAGE_TYPE_NAMES[template.damage_type] != "UNRESISTABLE" {
            continue;
        }
        let preferred = set.map_or(0, |s| s.preferred_against[i]);
        let kind_of = ctx.things.templates[list.objects[victim].template].kind_of;
        if preferred != 0 && kind_of & preferred != 0 {
            damage = 1e10;
            ready = status != WeaponStatus::OutOfAmmo;
        }
        if ready {
            if damage >= best {
                best = damage;
                decision = i;
                found = true;
            }
        } else if damage >= best_backup {
            best_backup = damage;
            decision_backup = i;
            found_backup = true;
        }
    }
    let weapons = &mut list.objects[object].weapon_set;
    if found {
        weapons.current = decision;
        Ok(true)
    } else if found_backup {
        weapons.current = decision_backup;
        Ok(true)
    } else {
        weapons.current = 0;
        Ok(false)
    }
}

/// `CMD_DEFAULT_SWITCH_WEAPON`, the bit in a weapon set's sources.
const CMD_DEFAULT_SWITCH_WEAPON: u32 = 1 << 4;

fn current_template<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<&'a WeaponTemplate> {
    current_weapons(list, ctx, object)[list.objects[object].weapon_set.current]
}

/// `getMoodMatrixActionAdjustment(MM_Action_Attack)`'s `MAA_Action_Ok`: a
/// computer player's sleeping units do not attack; a mob member and a
/// player's own unit always may.
fn mood_allows_attack(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_kind_of(thing, "INFANTRY") && is_kind_of(thing, "IGNORED_IN_GUI") {
        return true;
    }
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].player_type == PlayerType::Human
        || ai(list, object, module).attitude != AI_SLEEP
}

/// `AIUpdateInterface::aiAttackObject` from the AI, with no limit to its
/// shots, then `privateAttackObject`: the machine is cleared and enters
/// the attack; ended as it enters, it idles.
pub(crate) fn ai_attack_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
) -> io::Result<()> {
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    exit_state_to_clear(list, object, module)?;
    ai_mut(list, object, module).last_command_source = CommandSource::Ai;
    let id = list.objects[victim].id;
    match on_enter(list, ctx, object, module, id)? {
        Step::Continue => {
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .sleep_till = 0;
            Ok(())
        }
        Step::Success | Step::Failure => {
            exit_attack(list, object, module);
            enter_idle(list, ctx, object, module);
            Ok(())
        }
    }
}

/// `AIAttackState::onEnter`, its sub-machine starting in the aim state.
fn on_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: ObjectId,
) -> io::Result<Step> {
    let team = list.find(goal).map(|v| list.objects[v].team);
    let position = list
        .find(goal)
        .map_or([0.0; 3], |v| list.objects[v].position);
    ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine")
        .state = AiStateId::Attack(Box::new(AttackState {
        stage: AttackStage::Aim,
        goal,
        victim_team: team,
        original_victim_pos: position,
        can_turn_in_place: false,
        set_locomotor: false,
    }));
    if !mood_allows_attack(list, ctx, object, module) {
        return Ok(Step::Success);
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_out_of_ammo(list, ctx, object) && !is_kind_of(thing, "PROJECTILE") {
        return Ok(Step::Failure);
    }
    let victim = list
        .find(goal)
        .filter(|&v| !list.objects[v].effectively_dead);
    let Some(victim) = victim else {
        return Ok(Step::Failure);
    };
    let source = ai(list, object, module).last_command_source;
    if !choose_best_weapon(list, ctx, object, victim, source)? {
        return Ok(Step::Failure);
    }
    if current_template(list, ctx, object).is_some_and(|w| w.continue_attack_range > 0.0) {
        list.objects[object].status |= status_bit("IGNORING_STEALTH");
    }
    let step = init_sub_state(list, ctx, object, module)?;
    if step == Step::Continue {
        list.objects[object].status |= status_bit("IS_ATTACKING");
    }
    Ok(step)
}

/// `initDefaultState` of the sub-machine: entering aim, with its
/// transitions checked.
fn init_sub_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let step = enter_aim(list, ctx, object, module)?;
    sub_transitions(list, ctx, object, module, step)
}

/// `internalSetState`'s entering and `friend_checkForTransitions` of
/// `AttackStateMachine`: aim succeeds into firing and fails out of the
/// machine; firing goes back to aim either way. Continuing, a unit out of
/// range or unable to attack leaves.
fn sub_transitions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    mut step: Step,
) -> io::Result<Step> {
    for _ in 0..20 {
        let stage = attack(list, object, module).stage;
        match (step, stage) {
            (Step::Continue, _) => {
                if out_of_weapon_range(list, ctx, object, module)? {
                    exit_sub_state(list, object, module);
                    return chase_target(list, ctx, object);
                }
                if cannot_possibly_attack(list, ctx, object, module)? {
                    return Ok(Step::Failure);
                }
                return Ok(Step::Continue);
            }
            (Step::Success, AttackStage::Aim) => {
                exit_sub_state(list, object, module);
                step = enter_fire(list, ctx, object, module)?;
            }
            (Step::Failure, AttackStage::Aim) => return Ok(Step::Failure),
            (_, AttackStage::Fire) => {
                exit_sub_state(list, object, module);
                step = enter_aim(list, ctx, object, module)?;
            }
        }
    }
    Ok(Step::Failure)
}

/// `CHASE_TARGET`: the immobile's `FailureState` leaves the machine; going
/// after a victim is not ported.
fn chase_target(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> io::Result<Step> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_kind_of(thing, "IMMOBILE") {
        return Ok(Step::Failure);
    }
    Err(unsupported("a unit going after its victim is not ported"))
}

/// `AIAttackAimAtTargetState::onExit` or `AIAttackFireWeaponState::onExit`.
fn exit_sub_state(list: &mut ObjectList, object: usize, module: usize) {
    let stage = attack(list, object, module).stage;
    let o = &mut list.objects[object];
    match stage {
        AttackStage::Aim => o.status &= !status_bit("IS_AIMING_WEAPON"),
        AttackStage::Fire => {
            o.status &= !(status_bit("IS_FIRING_WEAPON") | status_bit("IGNORING_STEALTH"));
            let current = o.weapon_set.current;
            if let Some(weapon) = o.weapon_set.weapons[current].as_mut() {
                if weapon.pre_attack_finished_frame != 0 {
                    weapon.pre_attack_finished_frame = 0;
                }
            }
        }
    }
}

/// `getWhichTurretForCurWeapon`, for whether the weapon is on one.
fn is_current_weapon_on_turret(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    let current = list.objects[object].weapon_set.current;
    let Some(data) = module_data(list, ctx, object, module).and_then(ModuleData::ai_update) else {
        return false;
    };
    data.turrets
        .iter()
        .flatten()
        .any(|t| t.weapon_slots & (1 << current) != 0)
}

/// `AIAttackAimAtTargetState::onEnter`: whether it can turn in place, and
/// a contact weapon in range does not aim. Fire points within a container
/// and turrets are not ported.
fn enter_aim(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let state = ai(list, object, module);
    let can_turn_in_place = state
        .current_locomotor
        .is_some_and(|l| template(ctx, &state.locomotor_set.locomotors[l]).min_speed == 0.0);
    let attack_state = attack(list, object, module);
    attack_state.stage = AttackStage::Aim;
    attack_state.can_turn_in_place = can_turn_in_place;
    attack_state.set_locomotor = false;
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(Step::Failure);
    };
    if list.objects[object].contained_by.is_some() {
        return Err(unsupported("a rider's fire point is not ported"));
    }
    if is_current_weapon_on_turret(list, ctx, object, module) {
        return Err(unsupported("a turret's aim at its victim is not ported"));
    }
    let victim = victim_of(list, object, module);
    if let Some(victim) = victim {
        if is_contact_weapon(weapon) && is_within_attack_range(list, ctx, object, victim, weapon)? {
            return Ok(Step::Success);
        }
    }
    list.objects[object].status |= status_bit("IS_AIMING_WEAPON");
    Ok(Step::Continue)
}

/// `Weapon::getAutoReloadsClip`.
fn reloads_automatically(weapon: &WeaponTemplate) -> bool {
    WEAPON_RELOAD_NAMES[weapon.reload_type] == "YES"
}

/// `WeaponTemplate::isContactWeapon`.
fn is_contact_weapon(weapon: &WeaponTemplate) -> bool {
    weapon.attack_range - PATHFIND_CELL_SIZE_F * 0.25 < PATHFIND_CELL_SIZE_F
}

/// `getRelativeAngle2D`: the signed angle from the object's facing.
fn relative_angle(list: &ObjectList, object: usize, victim: usize) -> f32 {
    let (o, v) = (&list.objects[object], &list.objects[victim]);
    let (dx, dy) = (v.position[0] - o.position[0], v.position[1] - o.position[1]);
    let dist = (dx * dx + dy * dy).sqrt();
    if dist == 0.0 {
        return 0.0;
    }
    let angle = dy.atan2(dx) - o.orientation;
    iron_dunes_map::map_object::normalize_angle(angle).unwrap_or(0.0)
}

/// `AIAttackAimAtTargetState::update`: facing its victim, it succeeds.
/// Turning to it is not ported; a held unit whose victim leaves its range
/// fails.
fn update_aim(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(Step::Failure);
    };
    let victim = victim_of(list, object, module).filter(|&v| !list.objects[v].effectively_dead);
    let Some(victim) = victim else {
        return Ok(Step::Failure);
    };
    if is_current_weapon_on_turret(list, ctx, object, module) {
        return Err(unsupported("a turret's aim at its victim is not ported"));
    }
    const REL_THRESH: f32 = 0.035;
    let rel = relative_angle(list, object, victim);
    let aim_delta = weapon.aim_delta.max(REL_THRESH);
    if rel.abs() < aim_delta {
        return Ok(Step::Success);
    }
    Err(unsupported("a unit turning to aim is not ported"))
}

/// `AIAttackFireWeaponState::onEnter`: passive units come this far and no
/// further; `preFireCurrentWeapon` starts a weapon's pre-attack delay if
/// it may fire next frame. A team's common target is not ported.
fn enter_fire(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    attack(list, object, module).stage = AttackStage::Fire;
    if !mood_allows_attack(list, ctx, object, module) {
        return Ok(Step::Failure);
    }
    list.objects[object].status |= status_bit("IS_FIRING_WEAPON");
    let Some(template) = current_template(list, ctx, object) else {
        return Ok(Step::Continue);
    };
    if template.pre_attack_delay > 0 {
        let now = ctx.frame;
        let current = list.objects[object].weapon_set.current;
        let weapon = list.objects[object].weapon_set.weapons[current]
            .as_ref()
            .expect("a current weapon");
        if now + 1 >= weapon.when_we_can_fire_again {
            let bonus = compute_bonus(list, ctx, object, template)?;
            let delay = template.pre_attack_delay as f32 * bonus[BONUS_PRE_ATTACK];
            let weapon = list.objects[object].weapon_set.weapons[current]
                .as_mut()
                .expect("a current weapon");
            if delay as i32 > 0 {
                weapon.pre_attack_finished_frame = now + delay as u32;
            }
        }
    }
    Ok(Step::Continue)
}

/// `AIAttackFireWeaponState::update`: the shot, when the weapon is ready.
/// A weapon that keeps on through nearby targets is not ported.
fn update_fire(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let victim = victim_of(list, object, module).filter(|&v| !list.objects[v].effectively_dead);
    let Some(victim) = victim else {
        return Ok(Step::Failure);
    };
    let now = ctx.frame;
    let current = list.objects[object].weapon_set.current;
    let Some(weapon) = list.objects[object].weapon_set.weapons[current].as_mut() else {
        return Ok(Step::Failure);
    };
    match weapon.get_status(now) {
        WeaponStatus::PreAttack => return Ok(Step::Continue),
        WeaponStatus::ReadyToFire => {}
        _ => return Ok(Step::Failure),
    }
    fire_weapon_at_object(list, ctx, object, current, victim)?;
    let o = &mut list.objects[object];
    o.status &= !status_bit("IGNORING_STEALTH");
    Ok(Step::Success)
}

/// `outOfWeaponRangeObject`: its view blocked, or out of range. A weapon's
/// leech range is not ported.
fn out_of_weapon_range(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let Some(victim) = victim_of(list, object, module) else {
        return Ok(false);
    };
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(false);
    };
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let mut on_ground = is_doing_ground_movement(list, ctx, object, ai(list, object, module))?;
    if is_kind_of(thing, "IMMOBILE") || is_kind_of(thing, "SPAWNS_ARE_THE_WEAPONS") {
        on_ground = true;
    }
    if let Some(container) = o.contained_by {
        let c = &list.objects[container];
        let structure = is_kind_of(&ctx.things.templates[c.template], "STRUCTURE");
        if structure || c.status & super::OBJECT_STATUS_AIRBORNE_TARGET == 0 {
            on_ground = true;
        }
    }
    let v = &list.objects[victim];
    let height = v.position[2] - ground_height(ctx.terrain, v.position[0], v.position[1]);
    let significantly_above = height > -(3.0 * 3.0) * ctx.minefield.gravity;
    if !is_contact_weapon(weapon)
        && on_ground
        && !significantly_above
        && is_attack_view_blocked(list, ctx, object, victim)?
    {
        return Ok(true);
    }
    Ok(!is_within_attack_range(list, ctx, object, victim, weapon)?)
}

/// `Pathfinder::isAttackViewBlockedByObstacle`: only for those that need
/// the sight, the terrain from the top of a mobile attacker to the
/// victim's center, then the obstacles along the line.
fn is_attack_view_blocked(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    victim: usize,
) -> io::Result<bool> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if !ctx.ai_data.attack_uses_line_of_sight || !is_kind_of(thing, "ATTACK_NEEDS_LINE_OF_SIGHT") {
        return Ok(false);
    }
    if !is_kind_of(thing, "IMMOBILE") {
        if let Some(terrain) = ctx.terrain {
            let v = &list.objects[victim];
            let [x, y, z] = v.position;
            let center = if GEOMETRY_NAMES[v.geometry.geometry_type] == "SPHERE" {
                z
            } else {
                z + v.geometry.height * 0.5
            };
            if !terrain.is_clear_line_of_sight(eyes(list, object), [x, y, center]) {
                return Ok(true);
            }
        }
    }
    is_view_blocked_by_obstacle(list, object, victim)
}

/// `cannotPossiblyAttackObject`, continuing its target.
fn cannot_possibly_attack(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let Some(victim) = victim_of(list, object, module) else {
        return Ok(false);
    };
    Ok(!is_able_to_attack(list, ctx, object)?
        || !is_able_to_attack_specific_object(list, ctx, object, victim)?)
}

/// `AIAttackState::update`, every frame; its ending idles the unit.
pub(super) fn update_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let step = attack_step(list, ctx, object, module)?;
    if step != Step::Continue {
        exit_attack(list, object, module);
        enter_idle(list, ctx, object, module);
    }
    Ok(())
}

fn attack_step(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_out_of_ammo(list, ctx, object) && !is_kind_of(thing, "PROJECTILE") {
        return Ok(Step::Failure);
    }
    let victim = victim_of(list, object, module).filter(|&v| !list.objects[v].effectively_dead);
    let Some(victim) = victim else {
        return Ok(Step::Success);
    };
    let id = list.objects[victim].id;
    ai_mut(list, object, module).current_victim = id;
    let team = list.objects[victim].team;
    if attack(list, object, module).victim_team != Some(team)
        && relationship(list, ctx, object, victim) != Relationship::Enemies
    {
        return Ok(Step::Failure);
    }
    let source = ai(list, object, module).last_command_source;
    if !choose_best_weapon(list, ctx, object, victim, source)? {
        return Ok(Step::Failure);
    }
    let step = match attack(list, object, module).stage {
        AttackStage::Aim => update_aim(list, ctx, object, module)?,
        AttackStage::Fire => update_fire(list, ctx, object, module)?,
    };
    sub_transitions(list, ctx, object, module, step)
}

/// `AIAttackState::onExit`.
pub(super) fn exit_attack(list: &mut ObjectList, object: usize, module: usize) {
    exit_sub_state(list, object, module);
    let o = &mut list.objects[object];
    o.status &= !(status_bit("IS_FIRING_WEAPON")
        | status_bit("IS_AIMING_WEAPON")
        | status_bit("IS_ATTACKING")
        | status_bit("IGNORING_STEALTH"));
    ai_mut(list, object, module).current_victim = INVALID_ID;
}
