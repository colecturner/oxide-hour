//! `AIAttackState` (AIStates.cpp) with its `AttackStateMachine`, attacking
//! an object: the weapon chosen each frame by `WeaponSet`, the aim and the
//! shot, a weapon on a turret left to the turret, and a unit out of range
//! going after its victim ([`chase`]). Attacking a fixed position has no
//! victim to check or target: the primary weapon is chosen, the aim and fire
//! states face and shoot the machine's goal position, and being out of range
//! goes to the approach. A turret whose current weapon is on it takes the
//! position too, aiming and firing there with the same sweep and pitch rules
//! as at a victim. A mobile portable structure that can attack is a
//! rider that cannot steer its container, so its chase only waits for the
//! victim to come back into range. A weapon fired from inside an enclosing
//! container asks it for a fire point. `addTargeter` only matters to a jet,
//! whose attackers miss after it has attacked, and the `FiringTracker`'s
//! continuous fire is not kept.

use super::chase;
use super::mood::{
    attack_range, current_weapons, estimate_weapon_damage_in_slot, eyes, is_able_to_attack,
    is_able_to_attack_specific_object, is_pitch_limited, is_within_attack_range,
    is_within_target_pitch, victim_anti_mask,
};
use super::moving::{enter_idle, exit_state_to_clear, new_move_to};
use super::{
    ai, ai_mut, set_turret_target, template, turret_enter_hold, turret_exit, TurretStatus, AI_SLEEP,
};
use crate::contain::relationship;
use crate::death::status_bit;
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{
    AiCommand, AiStateId, AttackStage, AttackState, CommandSource, LocomotorGoalType, TurretState,
};
use crate::object::{
    find_weapon_template_set, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
    OBJECT_STATUS_DESTROYED, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{boundary_distance_2d_to_position, closest_object_to_position};
use crate::pathfind::destination::can_crush_or_squish;
use crate::pathfind::search::{
    is_view_blocked_by_obstacle, is_view_blocked_by_obstacle_at_position,
};
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::physics::{is_doing_ground_movement, relative_angle_2d};
use crate::player::{PlayerType, Relationship};
use crate::upgrade::{controlling_player, module_data};
use crate::weapon::{
    compute_bonus, fire_current_weapon_at_position, fire_weapon_at_object, Weapon, WeaponLock,
    WeaponStatus, BONUS_PRE_ATTACK, NO_MAX_SHOTS_LIMIT,
};
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::GEOMETRY_NAMES;
use iron_dunes_data::weapon::{WeaponTemplate, WEAPON_PREFIRE_NAMES, WEAPON_RELOAD_NAMES};
use std::io;

/// A state's `StateReturnType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Continue,
    Success,
    Failure,
}

/// A pursue or approach state of a new `AttackStateMachine`: a zeroed pool
/// block, so not yet waiting for a path.
pub(super) fn fresh_attack_move(
    list: &mut ObjectList,
    object: usize,
    module: usize,
) -> crate::module::MoveToState {
    let mut move_to = new_move_to(list, object, module, [0.0; 3], true);
    move_to.waiting_for_path = false;
    move_to
}

pub(super) fn attack(list: &mut ObjectList, object: usize, module: usize) -> &mut AttackState {
    match &mut ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine")
        .state
    {
        AiStateId::Attack(state) => state,
        AiStateId::AttackMoveTo(state) => state.attack.as_mut().expect("an attack"),
        AiStateId::Hunt(state) => state.attack.as_mut().expect("an attack"),
        AiStateId::Guard(state) => state.attack.as_mut().expect("an attack"),
        AiStateId::FollowWaypointPath(state) => state.attack.as_mut().expect("an attack"),
        _ => unreachable!("an attack"),
    }
}

/// `AIUpdateInterface::getGoalObject`: the AI machine's own goal, which an
/// attack sets. An attack move's, hunt's or guard's attack keeps its victim
/// on its own sub-machine, so the AI machine's goal stays as the command left
/// it (`privateAttackMoveToPosition` clears it, `AIUpdate.cpp:3593`).
pub(crate) fn goal_object(list: &ObjectList, object: usize, module: usize) -> ObjectId {
    match ai(list, object, module).machine.as_ref().map(|m| &m.state) {
        Some(AiStateId::Attack(state)) => state.goal,
        Some(_) => ai(list, object, module)
            .machine
            .as_ref()
            .map_or(INVALID_ID, |m| m.goal_object),
        None => INVALID_ID,
    }
}

fn victim_of(list: &mut ObjectList, object: usize, module: usize) -> Option<usize> {
    let goal = attack(list, object, module).goal;
    list.find(goal)
}

/// `WeaponSet::updateWeaponSet` (`reference/ea-WeaponSet.cpp:299-346`):
/// the set the object's flags select, its weapons loaded at once when the
/// set changes. A template that selects no set leaves the weapons as they
/// are, as the original's `if (set && ...)` does. A changed set releases
/// its lock and starts at the primary weapon unless the new set shares
/// weapon locks across sets.
pub(crate) fn update_weapon_set(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let Some(set) = find_weapon_template_set(thing, o.weapon_set_flags) else {
        return;
    };
    if o.weapon_set.set == Some(set) {
        return;
    }
    let templates = current_weapons(list, ctx, object);
    let now = ctx.frame;
    let shared_lock = thing.weapon_sets[set].weapon_lock_shared_across_sets;
    let weapons = &mut list.objects[object].weapon_set;
    weapons.made = true;
    weapons.set = Some(set);
    if !shared_lock {
        weapons.current = 0;
        weapons.lock = WeaponLock::NotLocked;
    }
    weapons.weapons = templates.map(|t| t.map(|t| Weapon::loaded(t, now)));
}

/// `Object::isOutOfAmmo`: every weapon it has, if any, out.
pub(super) fn is_out_of_ammo(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    update_weapon_set(list, ctx, object);
    let now = ctx.frame;
    list.objects[object]
        .weapon_set
        .weapons
        .iter_mut()
        .flatten()
        .all(|w| w.get_status(now) == WeaponStatus::OutOfAmmo)
}

/// `WeaponSetConditionType`: `WSF_INVALID` (-1), then `WSF_NONE`,
/// `WSF_FIRING`, `WSF_BETWEEN`, `WSF_RELOADING` and `WSF_PREATTACK`.
pub(crate) const WSF_INVALID: u8 = u8::MAX;
const WSF_NONE: u8 = 0;
const WSF_FIRING: u8 = 1;
const WSF_BETWEEN: u8 = 2;
const WSF_RELOADING: u8 = 3;
const WSF_PREATTACK: u8 = 4;

const SLOT_LETTERS: [&str; 3] = ["A", "B", "C"];

/// `s_allWeaponFireFlags[slot]`: the slot's firing, between-shots,
/// reloading, pre-attack and using-weapon conditions.
fn all_weapon_fire_flags(slot: usize) -> u128 {
    let l = SLOT_LETTERS[slot];
    [
        "FIRING_",
        "BETWEEN_FIRING_SHOTS_",
        "RELOADING_",
        "PREATTACK_",
        "USING_WEAPON_",
    ]
    .iter()
    .map(|p| crate::art::condition_bit(&format!("{p}{l}")))
    .fold(0, |a, b| a | b)
}

/// `WeaponSet::getModelConditionForWeaponSlot`: the slot's condition for
/// `a`, and `USING_WEAPON` for any but `WSF_NONE`.
fn model_condition_for_weapon_slot(slot: usize, a: u8) -> u128 {
    let l = SLOT_LETTERS[slot];
    let prefix = match a {
        WSF_FIRING => Some("FIRING_"),
        WSF_BETWEEN => Some("BETWEEN_FIRING_SHOTS_"),
        WSF_RELOADING => Some("RELOADING_"),
        WSF_PREATTACK => Some("PREATTACK_"),
        _ => None,
    };
    let mut flags = prefix.map_or(0, |p| crate::art::condition_bit(&format!("{p}{l}")));
    if a != WSF_NONE {
        flags |= crate::art::condition_bit(&format!("USING_WEAPON_{l}"));
    }
    flags
}

/// `Object::setFiringConditionForCurrentWeapon` (`ea-Object.cpp:1288-1296`):
/// the current slot's fire conditions become firing.
pub(crate) fn set_firing_condition_for_current_weapon(list: &mut ObjectList, object: usize) {
    let o = &mut list.objects[object];
    let slot = o.weapon_set.current;
    o.module_conditions = (o.module_conditions & !all_weapon_fire_flags(slot))
        | model_condition_for_weapon_slot(slot, WSF_FIRING);
}

/// `Object::adjustModelConditionForWeaponStatus` (`ea-Object.cpp:4707-4787`):
/// each held slot's fire conditions follow its weapon, firing on the frame
/// it shot, its status while attacking, and none otherwise or for any but
/// the current slot. A slot changes only when its condition does.
pub(crate) fn adjust_model_condition_for_weapon_status(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) {
    let now = ctx.frame;
    let o = &mut list.objects[object];
    for slot in 0..3 {
        let (status_bits, current) = (o.status, o.weapon_set.current);
        let Some(weapon) = o.weapon_set.weapons[slot].as_mut() else {
            o.last_weapon_condition[slot] = WSF_NONE;
            continue;
        };
        let attacking = status_bits & status_bit("IS_ATTACKING") != 0;
        let condition = if slot != current {
            WSF_NONE
        } else if weapon.last_fire_frame == now {
            WSF_FIRING
        } else if !attacking {
            WSF_NONE
        } else {
            let status = weapon.get_status(now);
            let mut condition = match status {
                WeaponStatus::ReadyToFire | WeaponStatus::OutOfAmmo => WSF_NONE,
                WeaponStatus::BetweenFiringShots => WSF_BETWEEN,
                WeaponStatus::ReloadingClip => WSF_RELOADING,
                WeaponStatus::PreAttack => WSF_PREATTACK,
            };
            if status == WeaponStatus::ReadyToFire
                && condition == WSF_NONE
                && status_bits & (status_bit("IS_AIMING_WEAPON") | status_bit("IS_FIRING_WEAPON"))
                    != 0
            {
                condition = WSF_BETWEEN;
            }
            condition
        };
        if condition != o.last_weapon_condition[slot] {
            o.last_weapon_condition[slot] = condition;
            o.module_conditions = (o.module_conditions & !all_weapon_fire_flags(slot))
                | model_condition_for_weapon_slot(slot, condition);
        }
    }
}

/// `WeaponSet::chooseBestWeaponForTarget`, preferring the most damage,
/// the ready above the unready, and the primary on a tie. A locked weapon
/// is kept.
pub(super) fn choose_best_weapon(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    victim: usize,
    source: CommandSource,
) -> io::Result<bool> {
    update_weapon_set(list, ctx, object);
    if list.objects[object].weapon_set.lock != WeaponLock::NotLocked {
        return Ok(true);
    }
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
        let mut damage = estimate_weapon_damage_in_slot(list, ctx, object, victim, template, i)?;
        let mut ready = status == WeaponStatus::ReadyToFire;
        // A slot whose turret is already aiming at the victim counts as
        // not ready (`ea-WeaponSet.cpp:872-874`).
        if let Some(module) = crate::pathfind::ai_module(list, object) {
            if super::is_weapon_slot_on_turret_and_aiming_at_target(
                list, ctx, object, module, i, victim,
            ) {
                ready = false;
            }
        }
        if damage <= 0.0 && DAMAGE_TYPE_NAMES[template.damage_type] != "UNRESISTABLE" {
            continue;
        }
        let preferred = set.map_or(0, |s| s.preferred_against[i]);
        let kind_of = ctx.things.templates[list.objects[victim].template].kind_of;
        // `victim->isKindOfMulti(preferredAgainst, KINDOFMASK_NONE)` is
        // `testSetAndClear`, which needs every bit of the mask
        // (`ea-BitFlags.h:247-261`): the Comanche's `VEHICLE STRUCTURE`
        // missile is preferred against nothing.
        if preferred != 0 && kind_of & preferred == preferred {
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

/// `okSrcs & CMD_DEFAULT_SWITCH_WEAPON` in `chooseBestWeaponForTarget`
/// masks with the enum's value, 4, not its bit (`1 << 4`): it tests the
/// `FROM_AI` bit, so a slot the AI may choose is open to every source.
const CMD_DEFAULT_SWITCH_WEAPON: u32 = 4;

/// `StateMachine::getGoalPosition`.
pub(super) fn goal_position(list: &ObjectList, object: usize, module: usize) -> [f32; 3] {
    ai(list, object, module)
        .machine
        .as_ref()
        .map_or([0.0; 3], |m| m.goal_position)
}

/// `WeaponSet::chooseBestWeaponForTarget` with no victim: a locked weapon is
/// kept; otherwise the primary slot is chosen, whatever it can do. This is
/// the whole of the original's null-victim branch.
fn choose_best_weapon_for_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    update_weapon_set(list, ctx, object);
    if list.objects[object].weapon_set.lock != WeaponLock::NotLocked {
        return true;
    }
    list.objects[object].weapon_set.current = 0;
    true
}

pub(crate) fn current_weapon_template<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<&'a WeaponTemplate> {
    current_template(list, ctx, object)
}

pub(super) fn current_template<'a>(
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

/// `AIAttackState::m_isForceAttacking` (`reference/ea-AIStates.cpp:5358-5366`)
/// has no field in the ported `AttackState`. The victim's team is written and
/// compared only in this module, so its top bit carries the flag; the rest
/// is still the team the attack started against.
const FORCE_ATTACK_TEAM_BIT: usize = 1usize << (usize::BITS - 1);

fn stored_victim_team(team: Option<usize>, forced: bool) -> Option<usize> {
    team.map(|team| {
        if forced {
            team | FORCE_ATTACK_TEAM_BIT
        } else {
            team
        }
    })
}

/// `ai->setTurretTargetObject(tur, victim, m_isForceAttacking)` from an
/// attack state: the turret is told whether the attack is forced.
pub(super) fn set_attack_turret_target(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
    victim: Option<usize>,
) {
    let force = is_forced_attack(attack(list, object, module));
    super::set_turret_target_forced(list, ctx, object, module, slot, victim, force);
}

fn is_forced_attack(state: &AttackState) -> bool {
    state
        .victim_team
        .is_some_and(|team| team & FORCE_ATTACK_TEAM_BIT != 0)
}

/// `AIAttackState::m_isAttackingObject`: only an object attack records its
/// victim's team on entering (`ea-AIStates.cpp:5529-5539`), and one entered
/// without a live victim fails at once, so a running attack has the team
/// exactly when it attacks an object. A position attack has none.
fn is_attacking_object(state: &AttackState) -> bool {
    state.victim_team.is_some()
}

fn victim_team_of(state: &AttackState) -> Option<usize> {
    state.victim_team.map(|team| team & !FORCE_ATTACK_TEAM_BIT)
}

/// `AIUpdateInterface::aiForceAttackObject` with a shot limit, through the
/// base `aiDoCommand` (`reference/ea-AIUpdate.cpp:2700-2702,3445-3460`): the
/// forced attack is the ordinary attack state marked as forced. The mark
/// makes `cannot_possibly_attack` use `ATTACK_CONTINUED_TARGET_FORCED`, which
/// ignores the player's relationship/script-targetable gate (same owner and
/// allies are valid).
pub fn ai_force_attack_object_with_max_shots(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    super::moving::assault_transport_command(
        list,
        object,
        module,
        source,
        super::moving::AssaultCommand::AttackObject,
    );
    let command = AiCommand::AttackObject {
        victim: list.objects[victim].id,
        max_shots: Some(max_shots),
        force: true,
    };
    // `aiDoCommand`'s gate, `isAllowedToRespondToAiCommands`: the dead and
    // a computer player's sleeping units refuse (`ea-AIUpdate.cpp:2596-2629`).
    if !super::face::allowed_to_respond(list, ctx, object, module, source) {
        return Ok(());
    }
    if super::jet::intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    if !attack_object_from_after_command(
        list, ctx, object, module, victim, max_shots, source, true,
    )? {
        return Ok(());
    }
    let set = &mut list.objects[object].weapon_set;
    let current = set.current;
    if let Some(weapon) = set.weapons[current].as_mut() {
        weapon.max_shot_count = max_shots;
    }
    Ok(())
}

/// `AIUpdateInterface::aiAttackObject` from the AI, with no limit to its
/// shots, then `privateAttackObject`: the machine is cleared and enters
/// the attack; ended as it enters, it idles.
pub fn ai_attack_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
) -> io::Result<()> {
    attack_object_from(list, ctx, object, module, victim, CommandSource::Ai)
}

/// `aiAttackObject` with a limit on its shots, set after the state is
/// entered (which clears it) on whatever weapon is then current.
pub fn ai_attack_object_with_max_shots(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    // `AssaultTransportAIUpdate::aiDoCommand` resets its own state for a
    // command from outside the AI and records the attack-object order.
    super::moving::assault_transport_command(
        list,
        object,
        module,
        source,
        super::moving::AssaultCommand::AttackObject,
    );
    let command = AiCommand::AttackObject {
        victim: list.objects[victim].id,
        max_shots: Some(max_shots),
        force: false,
    };
    // `aiDoCommand`'s gate, `isAllowedToRespondToAiCommands`: the dead and
    // a computer player's sleeping units refuse (`ea-AIUpdate.cpp:2596-2629`).
    if !super::face::allowed_to_respond(list, ctx, object, module, source) {
        return Ok(());
    }
    if super::jet::intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    if !attack_object_from_after_command(
        list, ctx, object, module, victim, max_shots, source, false,
    )? {
        return Ok(());
    }
    let set = &mut list.objects[object].weapon_set;
    let current = set.current;
    if let Some(weapon) = set.weapons[current].as_mut() {
        weapon.max_shot_count = max_shots;
    }
    Ok(())
}

pub(super) fn attack_object_from(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
    source: CommandSource,
) -> io::Result<()> {
    // `AssaultTransportAIUpdate::aiDoCommand` resets its own state for a
    // command from outside the AI and records the attack-object order.
    super::moving::assault_transport_command(
        list,
        object,
        module,
        source,
        super::moving::AssaultCommand::AttackObject,
    );
    // `aiDoCommand`'s gate: the dead and a computer player's sleeping units
    // refuse.
    if !super::face::allowed_to_respond(list, ctx, object, module, source) {
        return Ok(());
    }
    let command = AiCommand::AttackObject {
        victim: list.objects[victim].id,
        max_shots: None,
        force: false,
    };
    if super::jet::intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    if !attack_object_from_after_command(
        list,
        ctx,
        object,
        module,
        victim,
        NO_MAX_SHOTS_LIMIT,
        source,
        false,
    )? {
        return Ok(());
    }
    // `privateAttackObject` sets the shot limit on whatever weapon is
    // current once the state is set, even when `AIAttackState::onEnter`
    // failed before resetting it: a failed choice leaves the primary
    // current, and its limit is lifted all the same.
    let set = &mut list.objects[object].weapon_set;
    let current = set.current;
    if let Some(weapon) = set.weapons[current].as_mut() {
        weapon.max_shot_count = NO_MAX_SHOTS_LIMIT;
    }
    Ok(())
}

/// `privateAttackObject`, past `aiDoCommand`. `forced` is
/// `AI_FORCE_ATTACK_OBJECT`'s `m_isForceAttacking`; `max_shots` is the
/// limit a Chinook or Helix passes on to its passengers. False when a
/// Chinook's override returned before the base attack, or when the object
/// is effectively dead and `isAllowedToRespondToAiCommands` dropped the
/// whole command (`reference/ea-AIUpdate.cpp:2596-2629`): neither sets a
/// shot limit.
#[allow(clippy::too_many_arguments)]
fn attack_object_from_after_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
    max_shots: i32,
    source: CommandSource,
    forced: bool,
) -> io::Result<bool> {
    if list.objects[object].effectively_dead {
        return Ok(false);
    }
    if ai(list, object, module).chinook.is_some()
        && !chinook_attacks_with_passengers(list, ctx, object, victim, max_shots, source, forced)?
    {
        return Ok(false);
    }
    for passenger in transport_passengers_to_order(list, ctx, object, module, source)? {
        if !transport_passenger_takes_orders(list, ctx, passenger) {
            continue;
        }
        let Some(passenger_module) = crate::pathfind::ai_module(list, passenger) else {
            continue;
        };
        if forced {
            ai_force_attack_object_with_max_shots(
                list,
                ctx,
                passenger,
                passenger_module,
                victim,
                max_shots,
                source,
            )?;
        } else {
            ai_attack_object_with_max_shots(
                list,
                ctx,
                passenger,
                passenger_module,
                victim,
                max_shots,
                source,
            )?;
        }
    }
    exit_state_to_clear(list, ctx, object, module)?;
    super::moving::wake_up_now(list, ctx, object, module);
    // `setGoalObject` also takes the victim's position as the machine's goal
    // position, which `getCurrentVictimPos` hands out until the first update
    // records the victim. The goal object itself is kept in the attack state.
    let position = list.objects[victim].position;
    if let Some(machine) = ai_mut(list, object, module).machine.as_mut() {
        machine.goal_position = position;
    }
    ai_mut(list, object, module).last_command_source = source;
    let id = list.objects[victim].id;
    match on_enter_internal(list, ctx, object, module, id, forced)? {
        Step::Continue => {
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .sleep_till = 0;
            Ok(true)
        }
        Step::Success | Step::Failure => {
            exit_attack(list, ctx, object, module)?;
            enter_idle(list, ctx, object, module);
            Ok(true)
        }
    }
}

/// `AIAttackState::onEnter`, its sub-machine starting in the aim state.
pub(super) fn on_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: ObjectId,
) -> io::Result<Step> {
    on_enter_internal(list, ctx, object, module, goal, false)
}

/// [`on_enter`] for `AI_FORCE_ATTACK_OBJECT`'s state, whose
/// `m_isForceAttacking` is true.
fn on_enter_internal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: ObjectId,
    forced: bool,
) -> io::Result<Step> {
    // `AIAttackState::onEnter`'s `m_attackParameters`, when a guard stage
    // supplies its exit conditions: `AIGuardInnerState`'s already-true
    // radius ends that stage's attack before it starts, and the guard goes
    // on to the outer stage. The state is installed below so the guard's
    // `should_exit` reads this attack's goal.
    let guard_attack = matches!(
        ai(list, object, module)
            .machine
            .as_ref()
            .expect("a machine")
            .state,
        AiStateId::Guard(_)
    );
    // `m_follow`: only a plain or tunnel guard's attack-aggressor stage
    // builds its `AIAttackState` with `follow` (`AIGuard.cpp:840`,
    // `AITNGuard.cpp:813`); a retaliating guard's does not
    // (`AIGuardRetaliate.cpp:802`), nor does any other attack here.
    let follow = matches!(
        &ai(list, object, module)
            .machine
            .as_ref()
            .expect("a machine")
            .state,
        AiStateId::Guard(g) if g.stage == crate::module::GuardStage::AttackAggressor && !g.retaliate
    );
    let team = list.find(goal).map(|v| list.objects[v].team);
    let position = list
        .find(goal)
        .map_or([0.0; 3], |v| list.objects[v].position);
    // `AIAttackPursueTargetState` and `AIAttackApproachTargetState` are
    // `AIInternalMoveToState`s whose constructor leaves `m_waitingForPath`
    // unset (`reference/ea-AIStateMachine.h:257-265`), but every attack's
    // `onEnter` builds a new `AttackStateMachine` (`ea-AIStates.cpp:5523`)
    // whose states come from `newInstance`, which zeroes the pool block
    // (`GameMemory.h:619`, `ea-GameMemory.cpp:1700-1704`). So the flag
    // starts false, and the attack's first `computePath()` asks for its own
    // path even while the AI waits for an earlier one; only the base
    // `onEnter` then copies `ai->isWaitingForPath()`.
    let pursue_move = fresh_attack_move(list, object, module);
    let approach_move = pursue_move.clone();
    let new_state = Box::new(AttackState {
        stage: AttackStage::Aim,
        goal,
        victim_team: stored_victim_team(team, forced),
        original_victim_pos: position,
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
        follow,
        owner_goal: None,
    });
    let machine = ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine");
    match &mut machine.state {
        AiStateId::AttackMoveTo(state) => state.attack = Some(new_state),
        AiStateId::Hunt(state) => state.attack = Some(new_state),
        AiStateId::Guard(state) => state.attack = Some(new_state),
        AiStateId::FollowWaypointPath(state) => state.attack = Some(new_state),
        state => *state = AiStateId::Attack(new_state),
    }
    if !mood_allows_attack(list, ctx, object, module) {
        return Ok(Step::Success);
    }
    // `AIAttackState::onEnter`: "if we've met the conditions specified by
    // m_attackParameters, we consider ourselves successful." A guard's
    // attack carries the stage's `ExitConditions`; one whose target already
    // lies outside the stage's radius succeeds without asking for a path.
    // The next stage's attack (see `AIGuardOuterState`) then asks for the
    // path once, and the old locomotor goal and path keep the unit moving
    // while that search is queued. `AIGuardRetaliate...` also gives up once
    // it is beyond the standard guard range itself.
    if guard_attack && super::guard::should_exit(list, ctx, ctx.frame, object, module)? {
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
        super::jet::notify_victim_is_dead(list, ctx, object, module);
        return Ok(Step::Failure);
    };
    let source = ai(list, object, module).last_command_source;
    // `AIAttackState::chooseWeapon` adjusts the weapon conditions whether
    // or not a weapon was found.
    let found = choose_best_weapon(list, ctx, object, victim, source)?;
    adjust_model_condition_for_weapon_status(list, ctx, object);
    if !found {
        return Ok(Step::Failure);
    }
    let set = &mut list.objects[object].weapon_set;
    let current = set.current;
    let locked = set.lock != WeaponLock::NotLocked;
    if let Some(weapon) = set.weapons[current].as_mut() {
        weapon.max_shot_count = NO_MAX_SHOTS_LIMIT;
    }
    if current_template(list, ctx, object).is_some_and(|w| w.continue_attack_range > 0.0) {
        list.objects[object].status |= status_bit("IGNORING_STEALTH");
    }
    let held = list.objects[object].weapon_set.weapons[current].is_some();
    attack(list, object, module).locked_weapon_on_enter = (locked && held).then_some(current);
    let step = init_sub_state(list, ctx, object, module)?;
    if step == Step::Continue {
        list.objects[object].status |= status_bit("IS_ATTACKING");
        list.objects[object].module_conditions |= crate::art::condition_bit("ATTACKING");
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

/// `friend_checkForTransitions` fails a check entered at this depth.
pub(crate) const MAX_TRANSITION_DEPTH: u32 = 20;

/// `internalSetState`'s entering and `friend_checkForTransitions` of
/// `AttackStateMachine`: aim succeeds into firing and fails out of the
/// machine; firing goes back to aim either way. Continuing, a unit out of
/// range or wanting to squish its victim chases it, and one unable to
/// attack leaves. The chase pursues, then approaches, which succeeds back
/// into aim and fails out of the machine. An immobile unit's chase fails;
/// a mobile portable structure that can attack only waits in aim, since a
/// rider cannot steer its container.
///
/// Each step here is one nested `friend_checkForTransitions`, whose shared
/// depth counter fails the machine once it reaches 20: from no other
/// machine's transition 19 steps are checked, and a unit bouncing between
/// aim and the chase within one frame fails out on the twentieth before
/// testing its range. An attack entered from a guard's transition starts
/// deeper and has fewer.
fn sub_transitions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    step: Step,
) -> io::Result<Step> {
    let base = list.transition_depth;
    let result = sub_transitions_from(list, ctx, object, module, step, base);
    list.transition_depth = base;
    result
}

fn sub_transitions_from(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    mut step: Step,
    base: u32,
) -> io::Result<Step> {
    for depth in base + 1..MAX_TRANSITION_DEPTH {
        list.transition_depth = depth;
        let stage = attack(list, object, module).stage;
        crate::trace_obj!(
            ctx.frame,
            list.objects[object].id,
            "attack transition depth {depth} stage {stage:?} step {step:?}"
        );
        match (step, stage) {
            (Step::Continue, AttackStage::Pursue | AttackStage::Approach) => {
                return Ok(Step::Continue);
            }
            (Step::Continue, _) => {
                let goal = attack(list, object, module).goal;
                if goal == INVALID_ID {
                    // Position conditions: only `outOfWeaponRangePosition`
                    // moves to the chase, which for a position is the
                    // approach itself (there is no pursue state).
                    if !out_of_weapon_range_position(list, ctx, object, module)? {
                        return Ok(Step::Continue);
                    }
                    exit_sub_state(list, ctx, object, module)?;
                    if is_immobile(list, ctx, object) {
                        return Ok(Step::Failure);
                    }
                    if chases_in_place(list, ctx, object) {
                        // The portable-structure rider's `CHASE_TARGET` is a
                        // `ContinueState` whose one condition,
                        // `inWeaponRangeObject`, is true with no goal object
                        // (`outOfWeaponRangeObject` tests only a victim,
                        // `reference/ea-AIStates.cpp:1103-1162`). It goes
                        // straight back into aim, which is still out of
                        // range of the position, until the depth limit
                        // fails the attack.
                        step = enter_aim(list, ctx, object, module)?;
                        continue;
                    }
                    attack(list, object, module).stage = AttackStage::Approach;
                    step = chase::enter_approach(list, ctx, object, module)?;
                    continue;
                }
                let out_of_range = out_of_weapon_range(list, ctx, object, module, goal)?;
                if out_of_range || want_to_squish_target(list, ctx, object, module) {
                    exit_sub_state(list, ctx, object, module)?;
                    if is_immobile(list, ctx, object) {
                        return Ok(Step::Failure);
                    }
                    if chases_in_place(list, ctx, object) {
                        // `CHASE_TARGET`'s `ContinueState`: its only condition
                        // goes back to `AIM_AT_TARGET` when the weapon is in
                        // range, and otherwise it keeps waiting. A chase that
                        // begins already in range turns straight back into aim.
                        if out_of_range {
                            // Leaving `FIRE_WEAPON` for the wait must read as
                            // aim: otherwise the next frame would fire without
                            // checking range again, which the fire state never
                            // does.
                            attack(list, object, module).stage = AttackStage::Aim;
                            return Ok(Step::Continue);
                        }
                        step = enter_aim(list, ctx, object, module)?;
                        continue;
                    }
                    attack(list, object, module).stage = AttackStage::Pursue;
                    step = chase::enter_pursue(list, ctx, object, module)?;
                    continue;
                }
                if cannot_possibly_attack(list, ctx, object, module)? {
                    return Ok(Step::Failure);
                }
                return Ok(Step::Continue);
            }
            (Step::Success, AttackStage::Aim) => {
                exit_sub_state(list, ctx, object, module)?;
                step = enter_fire(list, ctx, object, module)?;
            }
            (Step::Failure, AttackStage::Aim) => return Ok(Step::Failure),
            (_, AttackStage::Fire) => {
                exit_sub_state(list, ctx, object, module)?;
                let goal = attack(list, object, module).goal;
                step = if goal == INVALID_ID {
                    enter_position_aim(list, ctx, object, module)?
                } else {
                    enter_aim(list, ctx, object, module)?
                };
            }
            (_, AttackStage::Pursue) => {
                exit_sub_state(list, ctx, object, module)?;
                attack(list, object, module).stage = AttackStage::Approach;
                step = chase::enter_approach(list, ctx, object, module)?;
            }
            (Step::Success, AttackStage::Approach) => {
                exit_sub_state(list, ctx, object, module)?;
                let goal = attack(list, object, module).goal;
                step = if goal == INVALID_ID {
                    enter_position_aim(list, ctx, object, module)?
                } else {
                    enter_aim(list, ctx, object, module)?
                };
            }
            (Step::Failure, AttackStage::Approach) => return Ok(Step::Failure),
        }
    }
    Ok(Step::Failure)
}

/// `wantToSquishTarget`: a computer player's crusher attacking a crushable
/// victim out in the open with a weapon on a turret.
fn want_to_squish_target(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    let Some(victim) = victim_of(list, object, module) else {
        return false;
    };
    if list.objects[victim].contained_by.is_some()
        || turret_for_current_weapon(list, ctx, object, module).is_none()
        || !ctx.ai_data.ai_crushes_infantry
    {
        return false;
    }
    let player = controlling_player(list, ctx, object);
    let thing = &ctx.things.templates[list.objects[object].template];
    ctx.players.players[player].player_type == PlayerType::Computer
        && can_crush_or_squish(list, ctx, object, victim)
        && !is_kind_of(thing, "DONT_AUTO_CRUSH_INFANTRY")
}

pub(super) fn is_immobile(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "IMMOBILE",
    )
}

/// Whether `CHASE_TARGET` is the ported waiting `ContinueState`: a mobile
/// portable structure that can attack rides on a mobile object and cannot
/// control its own motion.
fn chases_in_place(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    !is_kind_of(thing, "IMMOBILE")
        && is_kind_of(thing, "PORTABLE_STRUCTURE")
        && is_kind_of(thing, "CAN_ATTACK")
}

/// The current state's `onExit` in the `AttackStateMachine`.
fn exit_sub_state(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let stage = attack(list, object, module).stage;
    let o = &mut list.objects[object];
    match stage {
        AttackStage::Aim => {
            o.status &= !status_bit("IS_AIMING_WEAPON");
            let state = attack(list, object, module);
            if state.can_turn_in_place && state.set_locomotor {
                ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::None;
            }
        }
        AttackStage::Fire => exit_fire_weapon(list, object, ctx.frame),
        AttackStage::Pursue => chase::exit_pursue(list, object, module),
        AttackStage::Approach => chase::exit_approach(list, ctx, object, module)?,
    }
    Ok(())
}

/// `AIAttackFireWeaponState::onExit`: a pre-attack the target left before
/// the shot is cancelled, but only while the current weapon's `getStatus`
/// is still `PRE_ATTACK` (`reference/ea-AIStates.cpp:5320-5336`). A weapon
/// that has fired keeps its finished frame.
pub(super) fn exit_fire_weapon(list: &mut ObjectList, object: usize, now: u32) {
    let o = &mut list.objects[object];
    o.status &= !(status_bit("IS_FIRING_WEAPON") | status_bit("IGNORING_STEALTH"));
    let current = o.weapon_set.current;
    if let Some(weapon) = o.weapon_set.weapons[current].as_mut() {
        if weapon.get_status(now) == WeaponStatus::PreAttack {
            weapon.pre_attack_finished_frame = 0;
        }
    }
}

/// `TurretAI::isOwnersCurWeaponOnTurret`.
pub(super) fn is_owners_weapon_on_turret(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> bool {
    let current = list.objects[object].weapon_set.current;
    let Some(data) = module_data(list, ctx, object, module).and_then(ModuleData::ai_update) else {
        return false;
    };
    current_template(list, ctx, object).is_some()
        && data.turrets[slot]
            .as_ref()
            .is_some_and(|t| t.weapon_slots & (1 << current) != 0)
}

/// `TurretAI::isWeaponSlotOkToFire`: linked turrets fire the owner's
/// current weapon regardless of which slot they control; an unlinked one
/// fires only when the slot is one of its own.
fn is_weapon_slot_ok_to_fire(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> bool {
    turrets_linked(list, ctx, object, module)
        || is_owners_weapon_on_turret(list, ctx, object, module, slot)
}

/// `AIUpdateInterface::getWhichTurretForCurWeapon`.
pub(super) fn turret_for_current_weapon(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Option<usize> {
    (0..2).find(|&slot| {
        ai(list, object, module).turrets[slot].is_some()
            && is_owners_weapon_on_turret(list, ctx, object, module, slot)
    })
}

/// `AIUpdateInterface::getTurretTurnRate`.
fn turret_turn_rate(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> f32 {
    module_data(list, ctx, object, module)
        .and_then(ModuleData::ai_update)
        .and_then(|d| d.turrets[slot].as_ref())
        .map_or(0.0, |t| t.turn_rate)
}

fn turrets_linked(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    module_data(list, ctx, object, module)
        .and_then(ModuleData::ai_update)
        .is_some_and(|d| d.turrets_linked)
}

/// `TurretAI::setTurretTargetPosition`, on the object's turret if it has
/// it: a point takes the turret when the owner's current weapon is on it,
/// or when the turrets are linked; otherwise it is no target, for a turret
/// not linked to the others. The AI machine's goal position already holds
/// the point. A new point sets aiming from any other state; no point holds
/// an aiming turret. The state change wakes the turret.
pub(crate) fn set_turret_target_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) {
    if ai(list, object, module).turrets[slot].is_none() {
        return;
    }
    let linked = turrets_linked(list, ctx, object, module);
    let on_turret = is_owners_weapon_on_turret(list, ctx, object, module, slot);
    let accepted = linked || on_turret;
    let state = ai(list, object, module).turrets[slot]
        .as_ref()
        .expect("a turret")
        .state;
    {
        let t = ai_mut(list, object, module).turrets[slot]
            .as_mut()
            .expect("a turret");
        t.has_target = accepted;
        t.target_is_position = accepted;
        t.target = INVALID_ID;
        t.target_was_set_by_idle_mood = false;
        t.victim_team = None;
    }
    let aiming = matches!(state, TurretState::Aim | TurretState::Fire);
    let next = match (accepted, aiming) {
        (true, false) => TurretState::Aim,
        (false, true) => TurretState::Hold,
        _ => return,
    };
    let now = ctx.frame;
    turret_exit(list, ctx.frame, object, module, slot);
    let status = if next == TurretState::Hold {
        ai_mut(list, object, module).turrets[slot]
            .as_mut()
            .expect("a turret")
            .state = next;
        turret_enter_hold(list, ctx, object, module, slot)
    } else {
        ai_mut(list, object, module).turrets[slot]
            .as_mut()
            .expect("a turret")
            .state = next;
        TurretStatus::Continue
    };
    let t = ai_mut(list, object, module).turrets[slot]
        .as_mut()
        .expect("a turret");
    t.machine_sleep_till = match status {
        TurretStatus::Sleep(frames) => now.wrapping_add(frames),
        _ => 0,
    };
    t.sleep_until = now;
}

/// `AIAttackAimAtTargetState::onEnter`: whether it can turn in place; its
/// turret, or all linked ones, told of the victim; otherwise a contact
/// weapon in range does not aim; a rider in an enclosing container uses
/// its best fire point, which only a garrison has, and one outside it, as
/// a Helix's portable structure, uses the weapon's range.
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
    // A rider in an enclosing container asks it for the best fire point:
    // a garrison finds one, the others answer no.
    let in_range_override = match rider_fire_point(list, ctx, object) {
        RiderFirePoint::Weapon => None,
        RiderFirePoint::NotInRange => Some(false),
        RiderFirePoint::Garrison(container) => match victim_of(list, object, module) {
            Some(victim) => Some(crate::contain::attempt_best_fire_point_position(
                list,
                ctx,
                container,
                object,
                victim,
                |list| is_within_attack_range(list, ctx, object, victim, weapon),
            )?),
            None => Some(false),
        },
    };
    let victim = victim_of(list, object, module);
    if turrets_linked(list, ctx, object, module) {
        for slot in 0..2 {
            set_attack_turret_target(list, ctx, object, module, slot, victim);
        }
    } else if let Some(slot) = turret_for_current_weapon(list, ctx, object, module) {
        set_attack_turret_target(list, ctx, object, module, slot, victim);
    } else if let Some(victim) = victim {
        let in_range = match in_range_override {
            Some(in_range) => in_range,
            None => is_within_attack_range(list, ctx, object, victim, weapon)?,
        };
        if is_contact_weapon(weapon) && in_range {
            return Ok(Step::Success);
        }
    }
    list.objects[object].status |= status_bit("IS_AIMING_WEAPON");
    Ok(Step::Continue)
}

/// What `AIAttackAimAtTargetState::onEnter` asks for a rider's range
/// (`reference/community-AIStates.cpp:4953-4987`): a container that
/// `isEnclosingContainerFor` the rider answers with
/// `attemptBestFirePointPosition`, which only a garrison overrides; the
/// base `OpenContain` one is false, so a transport's or a bike's rider is
/// never in range. Riders on top (an overlord's first, a helix's portable
/// structure), parachutists and the riders of a non-enclosing garrison ask
/// their weapon.
enum RiderFirePoint {
    Weapon,
    Garrison(usize),
    NotInRange,
}

fn rider_fire_point(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> RiderFirePoint {
    let Some(container) = list.objects[object].contained_by else {
        return RiderFirePoint::Weapon;
    };
    match crate::contain::contain_module_data(list, ctx, container) {
        Some(ModuleData::GarrisonContain(d)) if d.is_enclosing_container => {
            RiderFirePoint::Garrison(container)
        }
        Some(ModuleData::GarrisonContain(_) | ModuleData::ParachuteContain(_)) => {
            RiderFirePoint::Weapon
        }
        Some(ModuleData::OverlordContain(_)) => {
            // `isEnclosingContainerFor` asks the literal list's first
            // rider, never a redirected one.
            if crate::contain::first_contained_own(list, container) == Some(object) {
                RiderFirePoint::Weapon
            } else {
                RiderFirePoint::NotInRange
            }
        }
        Some(ModuleData::HelixContain(_)) => {
            // `HelixContain::isEnclosingContainerFor` is false for the
            // portable structure it carries; infantry behind it get the
            // base `OpenContain` answer, false.
            let thing = &ctx.things.templates[list.objects[object].template];
            if is_kind_of(thing, "PORTABLE_STRUCTURE") {
                RiderFirePoint::Weapon
            } else {
                RiderFirePoint::NotInRange
            }
        }
        _ => RiderFirePoint::NotInRange,
    }
}

/// `Weapon::getAutoReloadsClip`.
fn reloads_automatically(weapon: &WeaponTemplate) -> bool {
    WEAPON_RELOAD_NAMES[weapon.reload_type] == "YES"
}

/// `WeaponTemplate::isContactWeapon`.
pub(super) fn is_contact_weapon(weapon: &WeaponTemplate) -> bool {
    weapon.attack_range - PATHFIND_CELL_SIZE_F * 0.25 < PATHFIND_CELL_SIZE_F
}

/// `AIAttackAimAtTargetState::update`: a weapon on a turret that turns is
/// the turret's to aim, and the body never succeeds with it; otherwise,
/// facing its victim, it succeeds. It turns in place to it, or heads for it
/// (keeping that goal after, so as not to wiggle). A held unit whose victim
/// leaves its range fails.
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
    if let Some(slot) = turret_for_current_weapon(list, ctx, object, module) {
        set_attack_turret_target(list, ctx, object, module, slot, Some(victim));
        if turret_turn_rate(list, ctx, object, module, slot) != 0.0 {
            return Ok(Step::Continue);
        }
    }
    const REL_THRESH: f32 = 0.035;
    let rel = relative_angle_2d(&list.objects[object], list.objects[victim].position);
    let aim_delta = weapon.aim_delta.max(REL_THRESH);
    if attack(list, object, module).can_turn_in_place {
        if rel.abs() > aim_delta {
            let desired = list.objects[object].orientation + rel;
            ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::Angle(desired);
            attack(list, object, module).set_locomotor = true;
        }
    } else {
        let position = list.objects[victim].position;
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionExplicit(position);
    }
    if rel.abs() < aim_delta {
        return Ok(Step::Success);
    }
    if list.objects[object].disabled_mask & (1 << crate::properties::DISABLED_HELD) != 0
        && !is_within_attack_range(list, ctx, object, victim, weapon)?
    {
        return Ok(Step::Failure);
    }
    Ok(Step::Continue)
}

/// `AIAttackAimAtTargetState::onEnter` with no victim object: a rider in an
/// enclosing garrison first takes its best fire point for the position; a
/// turret whose current weapon is on it, or every linked turret, takes the
/// position and the body leaves the aiming to it; otherwise a contact weapon
/// already in range succeeds while the rest keep aiming.
pub(super) fn enter_position_aim(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let state = ai(list, object, module);
    let can_turn_in_place = state
        .current_locomotor
        .is_some_and(|l| template(ctx, &state.locomotor_set.locomotors[l]).min_speed == 0.0);
    let position = goal_position(list, object, module);
    let attack_state = attack(list, object, module);
    attack_state.stage = AttackStage::Aim;
    attack_state.can_turn_in_place = can_turn_in_place;
    attack_state.set_locomotor = false;
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(Step::Failure);
    };
    // A rider asks its container as for an object victim: a garrison finds
    // the best fire point for the position, and the other enclosing
    // containers answer no.
    let in_firing_range = match rider_fire_point(list, ctx, object) {
        RiderFirePoint::Weapon => is_within_attack_range_at(list, ctx, object, position, weapon)?,
        RiderFirePoint::NotInRange => false,
        RiderFirePoint::Garrison(container) => crate::contain::attempt_best_fire_point_position_at(
            list,
            ctx,
            container,
            object,
            position,
            |list| is_within_attack_range_at(list, ctx, object, position, weapon),
        )?,
    };
    if turrets_linked(list, ctx, object, module) {
        for slot in 0..2 {
            set_turret_target_position(list, ctx, object, module, slot);
        }
    } else if let Some(slot) = turret_for_current_weapon(list, ctx, object, module) {
        set_turret_target_position(list, ctx, object, module, slot);
    } else if is_contact_weapon(weapon) && in_firing_range {
        return Ok(Step::Success);
    }
    list.objects[object].status |= status_bit("IS_AIMING_WEAPON");
    Ok(Step::Continue)
}

/// `AttackStateMachine::initDefaultState` for a position attack: enter the
/// position aim and follow its transitions, as the sub-machine's default
/// state does. `AIUpdateInterface::privateAttackPosition` starts the attack
/// this way.
pub(super) fn init_position_sub_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let step = enter_position_aim(list, ctx, object, module)?;
    sub_transitions(list, ctx, object, module, step)
}

/// `AIAttackAimAtTargetState::update` with no victim object: face the goal
/// position, turning in place or heading for it, and succeed once aimed.
fn update_position_aim(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(Step::Failure);
    };
    if let Some(slot) = turret_for_current_weapon(list, ctx, object, module) {
        set_turret_target_position(list, ctx, object, module, slot);
        // If the turret cannot turn, the body does the aiming.
        if turret_turn_rate(list, ctx, object, module, slot) != 0.0 {
            return Ok(Step::Continue);
        }
    }
    let position = goal_position(list, object, module);
    const REL_THRESH: f32 = 0.035;
    let rel = relative_angle_2d(&list.objects[object], position);
    let aim_delta = weapon.aim_delta.max(REL_THRESH);
    if attack(list, object, module).can_turn_in_place {
        if rel.abs() > aim_delta {
            let desired = list.objects[object].orientation + rel;
            ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::Angle(desired);
            attack(list, object, module).set_locomotor = true;
        }
    } else {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionExplicit(position);
    }
    if rel.abs() < aim_delta {
        return Ok(Step::Success);
    }
    if list.objects[object].disabled_mask & (1 << crate::properties::DISABLED_HELD) != 0
        && !is_within_attack_range_at(list, ctx, object, position, weapon)?
    {
        return Ok(Step::Failure);
    }
    Ok(Step::Continue)
}

fn enter_fire(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    attack(list, object, module).stage = AttackStage::Fire;
    let goal = attack(list, object, module).goal;
    enter_fire_weapon(list, ctx, object, module, goal)
}

/// `AIAttackFireWeaponState::onEnter`, for its machine's goal object (the
/// attack's, or a turret's when the state is the turret machine's
/// `TURRETAI_FIRE`): passive units come this far and no further; a team
/// that attacks in common takes the goal as its target when it has none;
/// `preFireCurrentWeapon` starts a weapon's pre-attack delay if it may
/// fire next frame.
pub(super) fn enter_fire_weapon(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: crate::object::ObjectId,
) -> io::Result<Step> {
    if !mood_allows_attack(list, ctx, object, module) {
        return Ok(Step::Failure);
    }
    let team = list.objects[object].team;
    if let Some(victim) = list.find(goal) {
        if ctx.teams.prototypes[ctx.teams.teams[team].prototype]
            .template
            .attack_common_target
            && super::hunt::team_target_object(list, ctx, team).is_none()
        {
            super::hunt::set_team_target_object(list, ctx, team, Some(victim));
        }
    }
    list.objects[object].status |= status_bit("IS_FIRING_WEAPON");
    let Some(template) = current_template(list, ctx, object) else {
        return Ok(Step::Continue);
    };
    let now = ctx.frame;
    let current = list.objects[object].weapon_set.current;
    let fires_next_frame = list.objects[object].weapon_set.weapons[current]
        .as_ref()
        .is_some_and(|weapon| now + 1 >= weapon.when_we_can_fire_again);
    // `Object::preFireCurrentWeapon`: a shot about to happen gives the
    // defector away, before the pre-attack delay is set.
    if fires_next_frame {
        crate::capture::clear_undetected_defector(list, object);
    }
    // `Weapon::getPreAttackDelay`: a per-clip delay only before a full
    // clip's first shot, a per-attack one only before the first shot at
    // this victim (never skipped at a position or a missing victim), a
    // per-shot one always.
    let skip_delay = match WEAPON_PREFIRE_NAMES.get(template.prefire_type) {
        Some(&"PER_CLIP") => {
            let ammo = list.objects[object].weapon_set.weapons[current]
                .as_ref()
                .map_or(0, |weapon| weapon.ammo_in_clip);
            template.clip_size > 0 && ammo < template.clip_size
        }
        Some(&"PER_ATTACK") => {
            let victim = list
                .find(goal)
                .map_or(crate::object::INVALID_ID, |v| list.objects[v].id);
            list.objects[object]
                .weapon_set
                .firing_tracker
                .consecutive_shots_at(victim)
                > 0
        }
        _ => false,
    };
    if template.pre_attack_delay > 0 && fires_next_frame && !skip_delay {
        let bonus = compute_bonus(list, ctx, object, template)?;
        let delay = template.pre_attack_delay as f32 * bonus[BONUS_PRE_ATTACK];
        let weapon = list.objects[object].weapon_set.weapons[current]
            .as_mut()
            .expect("a current weapon");
        if delay as i32 > 0 {
            weapon.pre_attack_finished_frame = now + delay as u32;
            if template.leech_range_weapon {
                weapon.set_leech_range_active(true);
            }
        }
    }
    Ok(Step::Continue)
}

/// `AIAttackFireWeaponState::update` for its machine's goal, the turret's
/// if it is one's: the shot, when the weapon is ready and, on a turret, is
/// one of that turret's. A goal other than the AI's current victim, as a
/// turret's own target is, gives way to the current victim, if any. A
/// weapon that keeps on through nearby targets retargets after a cleared
/// victim to the closest object it could attack around the original
/// victim's position.
pub(super) fn fire_weapon(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: ObjectId,
    turret: Option<usize>,
) -> io::Result<Step> {
    let victim = list
        .find(goal)
        .filter(|&v| !list.objects[v].effectively_dead);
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
    if let Some(slot) = turret {
        if !is_weapon_slot_ok_to_fire(list, ctx, object, module, slot) {
            return Ok(Step::Failure);
        }
    }
    // "must adjust the state BEFORE calling fireWeapon, for FX to work
    // correctly" (`ea-AIStates.cpp:5234-5235`).
    set_firing_condition_for_current_weapon(list, object);
    let continue_range =
        current_template(list, ctx, object).map_or(0.0, |w| w.continue_attack_range);
    let reloaded = fire_weapon_at_object(list, ctx, object, current, victim)?;
    // `Object::fireCurrentWeapon`: firing gives the defector away.
    crate::capture::clear_undetected_defector(list, object);
    // Object::fireCurrentWeapon: `reloaded` (`fireWeapon`'s result, not the
    // weapon's status after the firing tracker) releases a temporary lock
    // (`ea-Object.cpp:1484-1491`).
    let set = &mut list.objects[object].weapon_set;
    if reloaded && set.lock == WeaponLock::Temporarily {
        set.lock = WeaponLock::NotLocked;
    }
    let current_victim = ai(list, object, module).current_victim;
    if goal != current_victim {
        match turret {
            Some(slot) => {
                ai_mut(list, object, module).turrets[slot]
                    .as_mut()
                    .expect("a turret")
                    .target = current_victim;
            }
            None => {
                // `getMachine()->setGoalObject(getCurrentVictim())`: the
                // attack machine's goal. A nested attack's owning machine
                // keeps the victim it gave, which `AIAttackState::update`
                // reads next.
                let nested = !matches!(
                    ai(list, object, module).machine.as_ref().map(|m| &m.state),
                    Some(AiStateId::Attack(_))
                );
                let state = attack(list, object, module);
                if nested && state.owner_goal.is_none() {
                    state.owner_goal = Some(goal);
                }
                state.goal = current_victim;
                if state.owner_goal == Some(current_victim) {
                    state.owner_goal = None;
                }
            }
        }
    }
    let o = &mut list.objects[object];
    o.status &= !status_bit("IGNORING_STEALTH");
    // `AIAttackFireWeaponState::update`: a shot that cleared its victim, by
    // destroying it or by masking a mine, with a weapon that keeps on
    // through nearby targets, looks around the *original* victim's
    // position (not the current one) for the closest object the AI could
    // attack as a new target, controlled by the same player and with the
    // same map status. A hit becomes the machine goals, and the AI's
    // current victim on its next update; the original victim position stays
    // the first one. A turret's fire state has no original-victim position,
    // so it never retargets.
    let v = &list.objects[victim];
    let cleared = v.effectively_dead
        || v.status & OBJECT_STATUS_DESTROYED != 0
        || (is_kind_of(&ctx.things.templates[v.template], "MINE")
            && v.status & status_bit("MASKED") != 0);
    if turret.is_none() && continue_range > 0.0 && cleared {
        let original_pos = attack(list, object, module).original_victim_pos;
        let last_source = ai(list, object, module).last_command_source;
        let victim_player = controlling_player(list, ctx, victim);
        let off_map = list.objects[object].off_map;
        let found = closest_object_to_position(list, original_pos, continue_range, |other| {
            Ok(
                is_able_to_attack_specific_object(list, ctx, object, other, last_source)?
                    && controlling_player(list, ctx, other) == victim_player
                    && list.objects[other].off_map == off_map,
            )
        })?;
        if let Some(new_victim) = found {
            let id = list.objects[new_victim].id;
            let position = list.objects[new_victim].position;
            // `AIAttackState::notifyNewVictimChosen`: the machine goal and
            // the attack sub-machine goal, without touching
            // `m_originalVictimPos`. The AI's current victim is not set
            // here; `AIAttackState::update` copies the machine goal into it
            // on the next update.
            attack(list, object, module).goal = id;
            let machine = ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine");
            machine.goal_object = id;
            machine.goal_position = position;
        }
    }
    if let Some(slot) = turret {
        ai_mut(list, object, module).turrets[slot]
            .as_mut()
            .expect("a turret")
            .did_fire = true;
    }
    Ok(Step::Success)
}

/// `Weapon::fireWeapon` at a position as the linked-turret branch calls it:
/// the weapon set's shot accounting, but not through
/// `Object::fireCurrentWeapon`, so an undetected defector is not given
/// away. The shared position helper clears the private status and its
/// timer; this one puts both back.
fn fire_linked_weapon_at_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
) -> io::Result<()> {
    let o = &list.objects[object];
    let defector = o.status & crate::capture::UNDETECTED_DEFECTOR;
    let detection_end = o.defection_detection_end;
    let result = fire_current_weapon_at_position(list, ctx, object, pos);
    let o = &mut list.objects[object];
    o.status |= defector;
    o.defection_detection_end = detection_end;
    result
}

/// `AIAttackFireWeaponState::update` for a turret whose machine goal is a
/// fixed position: the current weapon's pre-attack delay, then, when the
/// current slot is the turret's to fire (or the turrets are linked), a shot
/// at the goal position. Linked turrets fire every weapon slot at the
/// position, in slot order, as the original's linked branch does, through
/// `Weapon::fireWeapon` so an undetected defector stays hidden; an unlinked
/// turret fires only the current weapon through `Object::fireCurrentWeapon`.
/// The weapon set's own accounting is kept for each shot, and the turret is
/// notified of the shot. The position form has no victim to retarget or
/// keep firing through.
pub(super) fn fire_weapon_at_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    turret: usize,
) -> io::Result<Step> {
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
    if !is_weapon_slot_ok_to_fire(list, ctx, object, module, turret) {
        return Ok(Step::Failure);
    }
    set_firing_condition_for_current_weapon(list, object);
    let position = goal_position(list, object, module);
    if turrets_linked(list, ctx, object, module) {
        for slot in 0..3 {
            if list.objects[object].weapon_set.weapons[slot].is_none() {
                continue;
            }
            list.objects[object].weapon_set.current = slot;
            fire_linked_weapon_at_position(list, ctx, object, position)?;
        }
        list.objects[object].weapon_set.current = current;
    } else {
        fire_current_weapon_at_position(list, ctx, object, position)?;
    }
    list.objects[object].status &= !status_bit("IGNORING_STEALTH");
    ai_mut(list, object, module).turrets[turret]
        .as_mut()
        .expect("a turret")
        .did_fire = true;
    Ok(Step::Success)
}

/// `AIAttackFireWeaponState::update` with no victim object: fire the current
/// weapon at the machine's goal position once it is ready, and succeed. The
/// position form has no victim to retarget or to keep firing through.
fn fire_position_weapon(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let position = goal_position(list, object, module);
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
    // As for a victim, the firing condition comes before the shot
    // (`AIStates.cpp:5276-5277`): a launch bone is the firing state's.
    set_firing_condition_for_current_weapon(list, object);
    // `Object::fireCurrentWeapon` releases a temporary lock itself when the
    // shot reloaded the clip.
    fire_current_weapon_at_position(list, ctx, object, position)?;
    list.objects[object].status &= !status_bit("IGNORING_STEALTH");
    Ok(Step::Success)
}

/// `outOfWeaponRangeObject` for its machine's goal: its view blocked, or out
/// of range. A weapon with leech range active temporarily has unlimited
/// range, so neither its blocked view nor its range matters (`AIStates.cpp`
/// gates both checks on `!hasLeechRange()`).
pub(super) fn out_of_weapon_range(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: ObjectId,
) -> io::Result<bool> {
    // Logged before the victim and weapon checks, as `AIStates.cpp` does.
    crate::logic_crc::with_crc_debug(|debug| {
        if let Some(debug) = debug {
            debug.log("outOfWeaponRangeObject()".to_string());
        }
    });
    let Some(victim) = list.find(goal) else {
        return Ok(false);
    };
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(false);
    };
    let current = list.objects[object].weapon_set.current;
    let has_leech_range = list.objects[object].weapon_set.weapons[current]
        .as_ref()
        .is_some_and(|weapon| weapon.has_leech_range());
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
    // `Object::calculateHeightAboveTerrain` measures from the victim's own
    // layer, so a victim driving on a bridge is on the ground here.
    let significantly_above = super::chase::is_significantly_above_terrain(list, ctx, victim);
    let view_blocked = !is_contact_weapon(weapon)
        && on_ground
        && !significantly_above
        && is_attack_view_blocked_at(list, ctx, object, o.position, victim, v.position)?;
    if !has_leech_range && view_blocked {
        return Ok(true);
    }
    Ok(!has_leech_range && !is_within_attack_range(list, ctx, object, victim, weapon)?)
}

/// `outOfWeaponRangePosition`: a weapon's view of the machine's goal position
/// blocked, or the position out of its range. A contained unit on the ground
/// or in a structure counts as on the ground; an immobile one always is.
pub(super) fn out_of_weapon_range_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let Some(weapon) = current_template(list, ctx, object) else {
        return Ok(false);
    };
    let position = goal_position(list, object, module);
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
    if on_ground && is_attack_view_blocked_at_position(list, ctx, object, o.position, position)? {
        return Ok(true);
    }
    Ok(!is_within_attack_range_at(
        list, ctx, object, position, weapon,
    )?)
}

/// `Weapon::isWithinAttackRange` from a position: the 2D distance between
/// the unit's bounds and the position (which has none), between the
/// minimum range and the weapon's range. This is the same arithmetic as the
/// chase's position form, kept here for the attack states that use it.
pub(crate) fn is_within_attack_range_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    pos: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<bool> {
    let bonus = compute_bonus(list, ctx, source, weapon)?;
    let dist_sqr = boundary_distance_2d_to_position(list, source, pos);
    let minimum = (weapon.minimum_attack_range - PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
    let range = attack_range(weapon, &bonus);
    Ok(dist_sqr >= minimum * minimum && dist_sqr <= range * range)
}

/// `Weapon::getAttackDistance` with no victim object: the weapon's range
/// alone. The victim's bounds are not there to add (`getAttackDistance` adds
/// neither the source's nor the victim's bounds when `victimObj` is null).
pub(crate) fn attack_distance_to_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    weapon: &WeaponTemplate,
) -> io::Result<f32> {
    let bonus = compute_bonus(list, ctx, source, weapon)?;
    Ok(attack_range(weapon, &bonus))
}

/// `getGoalDistanceSquared(source, goalPos, targetPos, ...)`: the squared 2D
/// distance between a place the unit could stand and a position, shrunk by
/// the unit's bounding circle (the position has none).
fn goal_distance_squared_to_position(
    list: &ObjectList,
    source: usize,
    goal: [f32; 3],
    target: [f32; 3],
) -> f32 {
    let dx = target[0] - goal[0];
    let dy = target[1] - goal[1];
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

/// `Weapon::isGoalPosWithinAttackRange` with no target object: the goal's
/// distance to the target position, a quarter of a cell inside either limit.
pub(crate) fn goal_pos_within_attack_range_to_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    goal: [f32; 3],
    target_pos: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<bool> {
    let quarter = PATHFIND_CELL_SIZE_F * 0.25;
    let bonus = compute_bonus(list, ctx, source, weapon)?;
    let range = attack_range(weapon, &bonus) - quarter;
    let dist_sqr = goal_distance_squared_to_position(list, source, goal, target_pos);
    // `getMinimumAttackRange()` is the raw minimum a quarter cell in, then
    // the oversize puts that quarter back: `max(raw, quarter)`.
    let minimum = (weapon.minimum_attack_range - quarter).max(0.0) + quarter;
    Ok(dist_sqr >= minimum * minimum && dist_sqr <= range * range)
}

/// `Pathfinder::isAttackViewBlockedByObstacle`, were the attacker at `at`:
/// only for those that need the sight, the terrain from the top of a mobile
/// attacker to the victim's center, then the obstacles along the line.
pub(crate) fn is_attack_view_blocked_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    at: [f32; 3],
    victim: usize,
    victim_pos: [f32; 3],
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
            let above = eyes(list, object)[2] - list.objects[object].position[2];
            if !terrain.is_clear_line_of_sight([at[0], at[1], at[2] + above], [x, y, center]) {
                return Ok(true);
            }
        }
    }
    is_view_blocked_by_obstacle(list, object, at, victim, victim_pos)
}

/// [`is_attack_view_blocked_at`] with no victim object: the terrain from the
/// top of a mobile attacker to the target position, then the obstacles along
/// the line. A target position is where it is, with no geometry center.
pub(crate) fn is_attack_view_blocked_at_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    at: [f32; 3],
    target: [f32; 3],
) -> io::Result<bool> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if !ctx.ai_data.attack_uses_line_of_sight || !is_kind_of(thing, "ATTACK_NEEDS_LINE_OF_SIGHT") {
        return Ok(false);
    }
    if !is_kind_of(thing, "IMMOBILE") {
        if let Some(terrain) = ctx.terrain {
            let above = eyes(list, object)[2] - list.objects[object].position[2];
            if !terrain.is_clear_line_of_sight([at[0], at[1], at[2] + above], target) {
                return Ok(true);
            }
        }
    }
    is_view_blocked_by_obstacle_at_position(list, object, at, target)
}

/// `TransportAIUpdate::privateAttackObject`, `privateForceAttackObject` and
/// `privateAttackPosition` before the base attack
/// (`reference/ea-TransportAIUpdate.cpp:67-196`): a command from a player or
/// a script to a transport whose container lets passengers fire goes to
/// every passenger as well, with no test of whether it can attack the
/// target. The list is `getContainedItemsList`'s, in its order; empty for
/// any other AI module.
pub(super) fn transport_passengers_to_order(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<Vec<usize>> {
    let o = &list.objects[object];
    let crate::module::ModuleKind::Behavior(i) = o.modules[module].kind else {
        return Ok(Vec::new());
    };
    if ctx.things.templates[o.template].behavior_modules[i]
        .name
        .as_slice()
        != b"TransportAIUpdate"
        || !matches!(source, CommandSource::Player | CommandSource::Script)
        || !crate::contain::has_contain(list, ctx, object)
        || !crate::contain::is_passenger_allowed_to_fire(list, ctx, object, None)?
    {
        return Ok(Vec::new());
    }
    Ok(super::group::rider_list(list, ctx, object))
}

/// The passenger test of [`transport_passengers_to_order`]'s loop: a
/// portable structure (an Overlord's gattling cannon) is passed over while
/// it is hacked, EMPed, subdued or paralysed.
pub(super) fn transport_passenger_takes_orders(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    passenger: usize,
) -> bool {
    // `DISABLED_HACKED`, `DISABLED_EMP`, `DISABLED_PARALYZED` and
    // `DISABLED_SUBDUED`.
    const DISABLED_KEEPS_PORTABLE_IDLE: u32 = (1 << 1) | (1 << 2) | (1 << 4) | (1 << 10);
    let thing = &ctx.things.templates[list.objects[passenger].template];
    !(is_kind_of(thing, "PORTABLE_STRUCTURE")
        && list.objects[passenger].disabled_mask & DISABLED_KEEPS_PORTABLE_IDLE != 0)
}

/// `ChinookAIUpdate::privateAttackObject` and `privateForceAttackObject`
/// before the base attack (`reference/ea-ChinookAIUpdate.cpp:1429-1590`):
/// false when it cannot attack (`KINDOF_CAN_ATTACK`), and the base attack
/// does not follow. A command from a player or a script first gives the
/// victim, with the same shot limit and force, to each infantry passenger
/// allowed to fire, then to a Helix's portable structure (`friend_getRider`)
/// unless it is hacked, EMPed, subdued or paralysed.
fn chinook_attacks_with_passengers(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    victim: usize,
    max_shots: i32,
    source: CommandSource,
    forced: bool,
) -> io::Result<bool> {
    // `DISABLED_HACKED`, `DISABLED_EMP`, `DISABLED_PARALYZED` and
    // `DISABLED_SUBDUED`.
    const DISABLED_KEEPS_PORTABLE_IDLE: u32 = (1 << 1) | (1 << 2) | (1 << 4) | (1 << 10);
    if !is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "CAN_ATTACK",
    ) {
        return Ok(false);
    }
    if !crate::contain::has_contain(list, ctx, object)
        || !matches!(source, CommandSource::Player | CommandSource::Script)
    {
        return Ok(true);
    }
    let order = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, who: usize| {
        let Some(who_module) = crate::pathfind::ai_module(list, who) else {
            return Ok(());
        };
        if forced {
            ai_force_attack_object_with_max_shots(
                list, ctx, who, who_module, victim, max_shots, source,
            )
        } else {
            ai_attack_object_with_max_shots(list, ctx, who, who_module, victim, max_shots, source)
        }
    };
    // `getContainedItemsList`'s order, held while each passenger's AI changes.
    for passenger in super::group::rider_list(list, ctx, object) {
        if !crate::contain::is_passenger_allowed_to_fire(list, ctx, object, Some(passenger))? {
            continue;
        }
        let thing = &ctx.things.templates[list.objects[passenger].template];
        if !is_kind_of(thing, "INFANTRY") {
            continue;
        }
        if is_kind_of(thing, "PORTABLE_STRUCTURE")
            && list.objects[passenger].disabled_mask & DISABLED_KEEPS_PORTABLE_IDLE != 0
        {
            continue;
        }
        order(list, ctx, passenger)?;
    }
    let helix = matches!(
        crate::contain::contain_module_data(list, ctx, object),
        Some(ModuleData::HelixContain(_))
    );
    if let Some(rider) = helix
        .then(|| crate::contain::helix_portable_structure(list, object))
        .flatten()
    {
        let thing = &ctx.things.templates[list.objects[rider].template];
        if is_kind_of(thing, "PORTABLE_STRUCTURE")
            && list.objects[rider].disabled_mask & DISABLED_KEEPS_PORTABLE_IDLE == 0
        {
            order(list, ctx, rider)?;
        }
    }
    Ok(true)
}

/// `HelixContain::isPassengerAllowedToFire`'s rider rule: a Helix's own
/// portable structure may always fire, whatever `PassengersAllowedToFire`
/// says. The shared container helper does not keep the Helix's
/// `m_portableStructureID` yet, so its answer is supplied here, with
/// `Object::isAbleToAttack`'s other automatic false conditions.
fn helix_portable_structure_may_attack(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    let Some(container) = list.objects[object].contained_by else {
        return false;
    };
    let thing = &ctx.things.templates[list.objects[object].template];
    if !is_kind_of(thing, "PORTABLE_STRUCTURE") || !is_kind_of(thing, "CAN_ATTACK") {
        return false;
    }
    if !matches!(
        crate::contain::contain_module_data(list, ctx, container),
        Some(ModuleData::HelixContain(_))
    ) || list.objects[container].contained_by.is_some()
    {
        return false;
    }
    let o = &list.objects[object];
    // `DISABLED_HACKED`, `DISABLED_EMP` and `DISABLED_SUBDUED`.
    const DISABLED_HACKED_EMP_SUBDUED: u32 = (1 << 1) | (1 << 2) | (1 << 10);
    o.status & status_bit("NO_ATTACK") == 0
        && o.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | status_bit("SOLD")) == 0
        && o.disabled_mask & DISABLED_HACKED_EMP_SUBDUED == 0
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
    let forced = is_forced_attack(attack(list, object, module));
    let source = ai(list, object, module).last_command_source;
    let able = is_able_to_attack(list, ctx, object)?
        || helix_portable_structure_may_attack(list, ctx, object);
    // `cannotPossiblyAttackObject` passes `ATTACK_CONTINUED_TARGET_FORCED`
    // for a forced attack. The ported ability check selects the same
    // relationship/script-targetable branch by command source, so a player's
    // forced attack checks as a non-player one; the weapon, stealth and
    // masked tests are unchanged, as they are in retail.
    let check_source = if forced && source == CommandSource::Player {
        CommandSource::Script
    } else {
        source
    };
    Ok(!able
        || !super::mood::is_able_to_attack_specific_object_forced(
            list,
            ctx,
            object,
            victim,
            check_source,
            forced,
        )?)
}

/// `AIAttackState::update`, every frame; its ending idles the unit.
/// `m_attackMoveMachine`'s `setState(AI_ATTACK_OBJECT)`: an attack that
/// ends on entering leaves the machine idle.
pub(super) fn enter_attack_of_attack_move(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: usize,
) -> io::Result<()> {
    let id = list.objects[victim].id;
    if on_enter(list, ctx, object, module, id)? != Step::Continue {
        exit_attack_of_attack_move(list, ctx, object, module)?;
    }
    Ok(())
}

/// `m_attackMoveMachine`'s `setState(AI_IDLE)`: the attack state's
/// `onExit` runs first, then the sub-machine's idle `onEnter`, which
/// resets the mood check and draws its sleep offset.
pub(super) fn exit_attack_of_attack_move(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let idle = super::attack_idle_machine(list, object, module);
    exit_attack(list, ctx, object, module)?;
    match &mut ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine")
        .state
    {
        AiStateId::AttackMoveTo(state) => state.attack = None,
        AiStateId::FollowWaypointPath(state) => state.attack = None,
        _ => {}
    }
    if let Some(which) = idle {
        super::enter_attack_idle(list, ctx, object, module, which);
    }
    Ok(())
}

/// `m_attackMoveMachine->updateStateMachine()`: whether the attack ended.
pub(super) fn update_attack_of_attack_move(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    if attack_step(list, ctx, object, module)? == Step::Continue {
        return Ok(false);
    }
    exit_attack_of_attack_move(list, ctx, object, module)?;
    Ok(true)
}

pub(super) fn update_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let step = attack_step(list, ctx, object, module)?;
    if step != Step::Continue {
        exit_attack(list, ctx, object, module)?;
        enter_idle(list, ctx, object, module);
    }
    Ok(())
}

pub(super) fn attack_step(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_out_of_ammo(list, ctx, object) && !is_kind_of(thing, "PROJECTILE") {
        return Ok(Step::Failure);
    }
    // `AIAttackState::update` of a position attack (`m_isAttackingObject`
    // false): no victim checks, the primary weapon (or the locked one), and
    // the same sub-machine. An object attack whose goal was cleared, as a
    // hunt's scan does when it finds no one, is not one: it finds no victim
    // below and succeeds (`ea-AIStates.cpp:5596-5602, 7219`).
    if !is_attacking_object(attack(list, object, module)) {
        choose_best_weapon_for_position(list, ctx, object);
        adjust_model_condition_for_weapon_status(list, ctx, object);
        let current = list.objects[object].weapon_set.current;
        if attack(list, object, module)
            .locked_weapon_on_enter
            .is_some_and(|locked| locked != current)
        {
            return Ok(Step::Failure);
        }
        match &list.objects[object].weapon_set.weapons[current] {
            Some(weapon) if weapon.max_shot_count > 0 => {}
            _ => return Ok(Step::Failure),
        }
        let stage = attack(list, object, module).stage;
        let waiting = stage == AttackStage::Aim
            && chases_in_place(list, ctx, object)
            && list.objects[object].status & status_bit("IS_AIMING_WEAPON") == 0;
        let step = if waiting {
            if out_of_weapon_range_position(list, ctx, object, module)? {
                return Ok(Step::Continue);
            }
            enter_position_aim(list, ctx, object, module)?
        } else {
            match stage {
                AttackStage::Aim => update_position_aim(list, ctx, object, module)?,
                AttackStage::Fire => fire_position_weapon(list, ctx, object, module)?,
                AttackStage::Pursue => chase::update_pursue(list, ctx, object, module)?,
                // A failed approach exits the sub-machine with failure
                // (`APPROACH_TARGET`'s `EXIT_MACHINE_WITH_FAILURE`,
                // `ea-AIStates.cpp:367-373`), in range or not.
                AttackStage::Approach => chase::update_approach(list, ctx, object, module)?,
            }
        };
        return sub_transitions(list, ctx, object, module, step);
    }
    // `getMachineGoalObject()`: a nested attack's owning machine may still
    // name the victim it gave after the fire state retargeted the attack
    // machine; `m_attackMachine->setGoalObject(victim)` then follows it.
    let owner_goal = attack(list, object, module).owner_goal;
    let victim = match owner_goal {
        Some(id) => list.find(id),
        None => victim_of(list, object, module),
    }
    .filter(|&v| !list.objects[v].effectively_dead);
    let Some(victim) = victim else {
        super::jet::notify_victim_is_dead(list, ctx, object, module);
        return Ok(Step::Success);
    };
    if owner_goal.is_some() {
        let id = list.objects[victim].id;
        let state = attack(list, object, module);
        state.goal = id;
        state.owner_goal = None;
    }
    let id = list.objects[victim].id;
    ai_mut(list, object, module).current_victim = id;
    let team = list.objects[victim].team;
    if victim_team_of(attack(list, object, module)) != Some(team)
        && relationship(list, ctx, object, victim) != Relationship::Enemies
    {
        let own_team = list.objects[object].team;
        if super::hunt::team_target_object(list, ctx, own_team) == Some(victim) {
            super::hunt::set_team_target_object(list, ctx, own_team, None);
        }
        super::jet::notify_victim_is_dead(list, ctx, object, module);
        return Ok(Step::Failure);
    }
    let source = ai(list, object, module).last_command_source;
    let found = choose_best_weapon(list, ctx, object, victim, source)?;
    adjust_model_condition_for_weapon_status(list, ctx, object);
    if !found {
        return Ok(Step::Failure);
    }
    let current = list.objects[object].weapon_set.current;
    if attack(list, object, module)
        .locked_weapon_on_enter
        .is_some_and(|locked| locked != current)
    {
        return Ok(Step::Failure);
    }
    match &list.objects[object].weapon_set.weapons[current] {
        Some(weapon) if weapon.max_shot_count > 0 => {}
        _ => return Ok(Step::Failure),
    }
    let goal = attack(list, object, module).goal;
    let stage = attack(list, object, module).stage;
    // A waiting portable-structure rider is in `CHASE_TARGET`'s
    // `ContinueState`, marked by `IS_AIMING_WEAPON` being clear while the
    // stage reads as aim: the aim exit cleared it on the way to fire, and a
    // fire state that finds its victim out of range returns here as aim. Its
    // only condition goes back into `AIM_AT_TARGET` when the weapon is in
    // range; until then it does nothing at all.
    let waiting = stage == AttackStage::Aim
        && chases_in_place(list, ctx, object)
        && list.objects[object].status & status_bit("IS_AIMING_WEAPON") == 0;
    let step = if waiting {
        if out_of_weapon_range(list, ctx, object, module, goal)? {
            return Ok(Step::Continue);
        }
        enter_aim(list, ctx, object, module)?
    } else {
        match stage {
            AttackStage::Aim => update_aim(list, ctx, object, module)?,
            AttackStage::Fire => fire_weapon(list, ctx, object, module, goal, None)?,
            AttackStage::Pursue => chase::update_pursue(list, ctx, object, module)?,
            AttackStage::Approach => chase::update_approach(list, ctx, object, module)?,
        }
    };
    sub_transitions(list, ctx, object, module, step)
}

/// `AIAttackState::onExit`.
pub(super) fn exit_attack(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    exit_sub_state(list, ctx, object, module)?;
    let o = &mut list.objects[object];
    o.status &= !(status_bit("IS_FIRING_WEAPON")
        | status_bit("IS_AIMING_WEAPON")
        | status_bit("IS_ATTACKING")
        | status_bit("IGNORING_STEALTH"));
    o.module_conditions &= !crate::art::condition_bit("ATTACKING");
    // `Object::clearLeechRangeModeForAllWeapons`: an aborted attack must not
    // leave a weapon with unlimited range.
    for weapon in o.weapon_set.weapons.iter_mut().flatten() {
        weapon.set_leech_range_active(false);
    }
    ai_mut(list, object, module).current_victim = INVALID_ID;
    for slot in 0..2 {
        set_turret_target(list, ctx, object, module, slot, None);
    }
    // `friend_setGoalObject(NULL)`: the AI's own machine forgets its goal
    // object, whichever machine the attack ran in. A tunnel guard's inner
    // attack that gives way to an aggressor thus drops the tunnel the
    // return stage had set, so the guard no longer enters it on touch.
    if let Some(machine) = ai_mut(list, object, module).machine.as_mut() {
        machine.goal_object = INVALID_ID;
    }
    Ok(())
}
