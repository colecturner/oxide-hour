// Based on EA's AIStates.cpp, AIUpdate.cpp, Team.cpp and Player.cpp;
// see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIHuntState` and `AIAttackAreaState`: every second the unit looks for
//! the closest enemy anywhere (within an area, when attacking one), and its
//! own `AIAttackThenIdleStateMachine` attacks it. Its idle state looks for
//! nothing and does nothing, the outer machine not being idle.
//! `AIAttackSquadState` shares the machine: it attacks the closest of a team's
//! members, and the next when that is done.

use super::attack::{
    attack, attack_step, exit_attack, is_immobile, is_out_of_ammo, on_enter, update_weapon_set,
    Step,
};
use super::jet::intercept_command;
use super::moving::{
    enter_idle, exit_state_to_clear, locked_into_reinforcement_run, machine, wake_up_now,
};
use super::{ai, ai_mut};
use crate::death::status_bit;
use crate::game_logic::is_kind_of;
use crate::module::{AiCommand, AiStateId, CommandSource, HuntState, IDLE_COUNTDOWN_DELAY};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID};
use crate::player::{PlayerType, DIFFICULTY_EASY, DIFFICULTY_HARD, DIFFICULTY_NORMAL};
use crate::upgrade::controlling_player;
use crate::weapon::WeaponLock;
use std::io;

/// `ENEMY_SCAN_RATE`, a second.
const ENEMY_SCAN_RATE: i32 = 30;
/// The reach of these states' search, which wants everything.
const HUNT_RANGE: f32 = 9999.9;

fn hunt(list: &mut ObjectList, object: usize, module: usize) -> &mut HuntState {
    match &mut machine(list, object, module).state {
        AiStateId::Hunt(state) => state,
        _ => unreachable!("a hunt"),
    }
}

/// `Team::getTeamTargetObject`: one stealthed and unseen, dead, inside
/// something or in the air is forgotten.
pub(crate) fn team_target_object(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
) -> Option<usize> {
    let id = ctx.teams.teams[team].common_attack_target;
    if id == INVALID_ID {
        return None;
    }
    let target = list.find(id).filter(|&target| {
        let o = &list.objects[target];
        let hidden = o.status & status_bit("STEALTHED") != 0
            && o.status & status_bit("DETECTED") == 0
            && o.status & status_bit("DISGUISED") == 0;
        !hidden
            && !o.effectively_dead
            && o.contained_by.is_none()
            && !is_kind_of(&ctx.things.templates[o.template], "AIRCRAFT")
    });
    if target.is_none() {
        ctx.teams.teams[team].common_attack_target = INVALID_ID;
    }
    target
}

/// `Team::setTeamTargetObject` (`reference/ea-Team.cpp:1503-1515`): only
/// computer players attack in common, and not at the easy difficulty.
pub(crate) fn set_team_target_object(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    target: Option<usize>,
) {
    let Some(target) = target else {
        ctx.teams.teams[team].common_attack_target = INVALID_ID;
        return;
    };
    let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    if ctx.players.players[owner].player_type == PlayerType::Computer {
        if player_difficulty(list, ctx, owner) == DIFFICULTY_EASY {
            return;
        }
        ctx.teams.teams[team].common_attack_target = list.objects[target].id;
    }
}

/// `Object::isMobile`: not `KINDOF_IMMOBILE` and no disabled bit. The hunt
/// and attack-area commands ignore a unit that is not mobile; attack-team
/// does not (it never asks `isMobile`).
fn is_mobile(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    !is_immobile(list, ctx, object) && list.objects[object].disabled_mask == 0
}

/// `aiDoCommand`'s gate, `isAllowedToRespondToAiCommands` (the dead and a
/// computer player's sleeping units refuse; `ScriptActions::doTeamHunt` on
/// a sleeping patrol does nothing). The overriding modules' work before
/// their own gate is done first and survives a refusal: an assault
/// transport resets its orders, a jet finds its producer location, a
/// Chinook forgets its airfield for healing and a dozer stops showing it
/// builds (`AssaultTransportAIUpdate.cpp:84-115`, `JetAIUpdate.cpp:2577`,
/// `ChinookAIUpdate.cpp:1292`, `DozerAIUpdate.cpp:2449`,
/// `WorkerAIUpdate.cpp:1047`).
pub(super) fn refuses_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> bool {
    super::moving::reset_assault_transport_for_command(list, object, module, source);
    if ai(list, object, module).jet.is_some() {
        super::jet::get_producer_location(list, ctx, object, module);
    }
    if ai(list, object, module).chinook.is_some() {
        super::chinook::set_airfield_for_healing(list, ctx, object, module, INVALID_ID);
    }
    if ai(list, object, module).dozer.is_some() {
        list.objects[object].module_conditions &=
            !crate::art::condition_bit("ACTIVELY_CONSTRUCTING");
    }
    !super::face::allowed_to_respond(list, ctx, object, module, source)
}

/// `aiHunt`, through `aiDoCommand`, then `privateHunt`: a unit that may not
/// respond to AI commands (`isAllowedToRespondToAiCommands`: the dead and a
/// computer player's sleeping units), an immobile or disabled unit and a
/// projectile ignore it.
pub fn ai_hunt(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<()> {
    if refuses_command(list, ctx, object, module, source)
        || intercept_command(list, ctx, object, module, AiCommand::Hunt, source)?
    {
        return Ok(());
    }
    if !is_mobile(list, ctx, object) || is_projectile(list, ctx, object) {
        return Ok(());
    }
    enter(list, ctx, object, module, source, false)
}

/// `aiAttackArea`, through `aiDoCommand`, then `privateAttackArea`: as
/// [`ai_hunt`], remembering the trigger area to guard.
pub fn ai_attack_area(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    area: usize,
    source: CommandSource,
) -> io::Result<()> {
    if refuses_command(list, ctx, object, module, source)
        || intercept_command(
            list,
            ctx,
            object,
            module,
            AiCommand::AttackArea(area),
            source,
        )?
    {
        return Ok(());
    }
    if !is_mobile(list, ctx, object) || is_projectile(list, ctx, object) {
        return Ok(());
    }
    ai_mut(list, object, module).area_to_guard = Some(area);
    enter(list, ctx, object, module, source, true)
}

/// `aiAttackTeam`, through `aiDoCommand`, then `privateAttackTeam`: the
/// machine cleared, the victim team's members its squad.
pub fn ai_attack_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    team: usize,
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    if refuses_command(list, ctx, object, module, source)
        || intercept_command(
            list,
            ctx,
            object,
            module,
            AiCommand::AttackTeam { team, max_shots },
            source,
        )?
    {
        return Ok(());
    }
    let squad: Vec<_> = ctx.teams.teams[team]
        .members
        .iter()
        .map(|&member| list.objects[member].id)
        .collect();
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    wake_up_now(list, ctx, object, module);
    ai_mut(list, object, module).last_command_source = source;
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::Hunt(Box::new(HuntState {
        is_area: false,
        squad: Some(squad),
        next_enemy_scan_time: 0,
        goal: INVALID_ID,
        attack: None,
        idle_inited: false,
    }));
    let goal = choose_victim(list, ctx, object, module)?
        .map_or(INVALID_ID, |victim| list.objects[victim].id);
    hunt(list, object, module).goal = goal;
    enter_attack(list, ctx, object, module)?;
    wake_up_now(list, ctx, object, module);
    update_weapon_set(list, ctx, object);
    let set = &mut list.objects[object].weapon_set;
    let current = set.current;
    if let Some(weapon) = set.weapons[current].as_mut() {
        weapon.max_shot_count = max_shots;
    }
    Ok(())
}

/// `Player::getPlayerDifficulty`: the AI's own difficulty, else the script
/// engine's global one.
fn player_difficulty(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize) -> i32 {
    let global = list
        .scripts
        .as_ref()
        .map_or(DIFFICULTY_NORMAL, |e| e.global_difficulty);
    ctx.players.players[player].get_player_difficulty(global)
}

/// `AIAttackSquadState::chooseVictim` (`reference/ea-AIStates.cpp:
/// 5928-6022`): a computer player's unit asleep attacks no one, one passive
/// only its last attacker. Otherwise the controlling player's difficulty
/// picks, a player's order and `ChooseVictimAlwaysUsesNormal` overriding it
/// with hard and normal: easy a random selectable member, normal the closest
/// living member of the squad with its map status
/// (`PartitionFilterAcceptOnSquad` also refuses what is effectively dead,
/// `ea-PartitionManager.cpp:5265-5268`), hard the first selectable one.
fn choose_victim(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<usize>> {
    let squad = hunt(list, object, module)
        .squad
        .clone()
        .expect("a squad to attack");
    let player = controlling_player(list, ctx, object);
    if ctx.players.players[player].player_type != PlayerType::Human {
        let attitude = ai(list, object, module).attitude;
        if attitude == super::AI_SLEEP {
            return Ok(None);
        }
        if attitude == super::AI_PASSIVE {
            return Ok(list.find(crate::body::last_damage_source(&list.objects[object])));
        }
    }
    let mut difficulty = player_difficulty(list, ctx, player);
    if ai(list, object, module).last_command_source == CommandSource::Player {
        difficulty = DIFFICULTY_HARD;
    }
    if list
        .scripts
        .as_ref()
        .is_some_and(|e| e.choose_victim_always_uses_normal)
    {
        difficulty = DIFFICULTY_NORMAL;
    }
    match difficulty {
        DIFFICULTY_EASY | DIFFICULTY_HARD => {
            let live = live_squad_objects(list, ctx, object, module);
            if difficulty == DIFFICULTY_HARD {
                return Ok(live.first().copied());
            }
            if live.is_empty() {
                return Ok(None);
            }
            let pick = ctx.random.inclusive_i32(0, live.len() as i32 - 1);
            Ok(Some(live[pick as usize]))
        }
        DIFFICULTY_NORMAL => {
            let off_map = list.objects[object].off_map;
            crate::partition::closest_object_by_center(
                list,
                object,
                crate::partition::HUGE_DIST,
                |other| {
                    let o = &list.objects[other];
                    Ok(squad.contains(&o.id) && !o.effectively_dead && o.off_map == off_map)
                },
            )
        }
        _ => Ok(None),
    }
}

/// `Squad::getLiveObjects`: the squad's objects that still exist, in its
/// order, with the ids of the rest erased (`getAllObjects`), less those
/// that are not selectable.
fn live_squad_objects(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Vec<usize> {
    let mut squad = hunt(list, object, module)
        .squad
        .take()
        .expect("a squad to attack");
    squad.retain(|&id| list.find(id).is_some());
    let live = squad
        .iter()
        .filter_map(|&id| list.find(id))
        .filter(|&other| crate::dispatch::selection::is_selectable(list, ctx, other))
        .collect();
    hunt(list, object, module).squad = Some(squad);
    live
}

fn is_projectile(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "PROJECTILE",
    )
}

/// The machine cleared and the state's `onEnter`: the first scan comes at a
/// random time within the rate, and the sub-machine's default state is its
/// attack, which has no goal and so ends at once. While
/// `AIMoveAndEvacuateState` or `AIMoveAndDeleteState` has the machine locked,
/// `privateHunt`'s and `privateAttackArea`'s `clear` and `setState` are
/// refused (`StateMachine.cpp:354-361, 545-552`) and only the command source
/// is set: an airborne transport a team evacuates keeps its run through a
/// later team hunt.
fn enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
    is_area: bool,
) -> io::Result<()> {
    if locked_into_reinforcement_run(list, object, module) {
        ai_mut(list, object, module).last_command_source = source;
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    wake_up_now(list, ctx, object, module);
    ai_mut(list, object, module).last_command_source = source;
    let next_enemy_scan_time = ctx.frame + ctx.random.inclusive_i32(0, ENEMY_SCAN_RATE) as u32;
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::Hunt(Box::new(HuntState {
        is_area,
        squad: None,
        next_enemy_scan_time,
        goal: INVALID_ID,
        attack: None,
        idle_inited: false,
    }));
    enter_attack(list, ctx, object, module)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `setState(AI_ATTACK_OBJECT)` of the sub-machine, at its goal.
fn enter_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let goal = hunt(list, object, module).goal;
    if on_enter(list, ctx, object, module, goal)? != Step::Continue {
        end_attack(list, ctx, object, module)?;
    }
    Ok(())
}

/// The sub-machine's attack ending, for its idle state: `AIIdleState::onEnter`.
fn end_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    exit_attack(list, ctx, object, module)?;
    let state = hunt(list, object, module);
    state.attack = None;
    state.idle_inited = true;
    let now = ctx.frame;
    let force_idle_frames = ctx.force_idle_frames;
    ctx.random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY);
    ai_mut(list, object, module).reset_next_mood_check_time(now, force_idle_frames);
    Ok(())
}

/// `AIHuntState::onExit` or `AIAttackAreaState::onExit`: the sub-machine goes,
/// and leaving a hunt releases a temporary weapon lock.
pub(super) fn on_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if hunt(list, object, module).attack.is_some() {
        exit_attack(list, ctx, object, module)?;
        hunt(list, object, module).attack = None;
    }
    let state = hunt(list, object, module);
    if !state.is_area && state.squad.is_none() {
        let set = &mut list.objects[object].weapon_set;
        if set.lock == WeaponLock::Temporarily {
            set.lock = WeaponLock::NotLocked;
        }
    }
    Ok(())
}

/// The victim of a hunt's scan: a team attacking in common wants its target
/// unless something of higher priority turns up, and a player's all-out hunt
/// looks again without its priorities. Nothing found ends a hunt only if it
/// is not all-out; the caller does that.
fn hunt_victim(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<usize>> {
    let team = list.objects[object].team;
    let common = ctx.teams.prototypes[ctx.teams.teams[team].prototype]
        .template
        .attack_common_target;
    let team_victim = if common {
        team_target_object(list, ctx, team)
    } else {
        None
    };
    let info = ai(list, object, module).attack_info;
    if team_victim.is_some() && info.is_none() {
        return Ok(team_victim);
    }
    let mut victim = super::mood::find_enemy_anywhere(list, ctx, object, HUNT_RANGE, info, None)?;
    let player = controlling_player(list, ctx, object);
    if victim.is_none() && ctx.players.players[player].units_should_hunt {
        victim = super::mood::find_enemy_anywhere(list, ctx, object, HUNT_RANGE, None, None)?;
    }
    if common {
        if let (Some(team_target), Some(info)) = (team_victim, info) {
            let sets = &list
                .scripts
                .as_ref()
                .expect("the script engine")
                .attack_infos;
            let priority = |at: usize| sets[info].priority(list.objects[at].template);
            if victim.is_none() || priority(team_target) >= victim.map_or(0, priority) {
                victim = Some(team_target);
            }
        }
        set_team_target_object(list, ctx, team, victim);
    }
    Ok(victim)
}

/// `AIHuntState::update` and `AIAttackAreaState::update`.
pub(super) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if hunt(list, object, module).squad.is_some() {
        return update_squad(list, ctx, object, module);
    }
    let now = ctx.frame;
    if now >= hunt(list, object, module).next_enemy_scan_time {
        if is_out_of_ammo(list, ctx, object) && !is_projectile(list, ctx, object) {
            return leave(list, ctx, object, module);
        }
        super::check_for_crate_to_pickup(list, object, module);
        hunt(list, object, module).next_enemy_scan_time = now + ENEMY_SCAN_RATE as u32;
        let is_area = hunt(list, object, module).is_area;
        let area = ai(list, object, module).area_to_guard;
        if is_area && area.is_none() {
            return leave(list, ctx, object, module);
        }
        let victim = if is_area {
            let info = ai(list, object, module).attack_info;
            super::mood::find_enemy_anywhere(list, ctx, object, HUNT_RANGE, info, area)?
        } else {
            hunt_victim(list, ctx, object, module)?
        };
        let id = victim.map_or(INVALID_ID, |victim| list.objects[victim].id);
        let state = hunt(list, object, module);
        state.goal = id;
        let idle = state.attack.is_none();
        if !idle {
            // `m_huntMachine->setGoalObject(victim)`: the owning machine's
            // goal, which `AIAttackState::update` reads with
            // `getMachineGoalObject()` and passes on to its attack machine
            // (`ea-AIStates.cpp:5596-5656`). It replaces any victim the
            // hunt gave before the fire state retargeted the attack, such as
            // a structure whose death left the attack on its rebuild hole.
            let state = attack(list, object, module);
            state.owner_goal = (state.goal != id).then_some(id);
        } else if victim.is_some() {
            enter_attack(list, ctx, object, module)?;
        }
        let ends = if is_area {
            victim.is_none()
        } else {
            let player = controlling_player(list, ctx, object);
            !ctx.players.players[player].units_should_hunt
                && hunt(list, object, module).attack.is_none()
                && victim.is_none()
        };
        if ends {
            return leave(list, ctx, object, module);
        }
    }
    if hunt(list, object, module).attack.is_some() {
        if attack_step(list, ctx, object, module)? != Step::Continue {
            end_attack(list, ctx, object, module)?;
        }
    } else {
        update_idle(list, object, module);
    }
    Ok(())
}

/// The sub-machine's `AIIdleState::update`, which looks for no targets:
/// only `doInitIdleState`, once after going idle. The outer machine is not
/// idle, so it just clears the locomotor goal and the current victim; a jet
/// whose attack ended stops flying at its target and circles.
fn update_idle(list: &mut ObjectList, object: usize, module: usize) {
    let state = hunt(list, object, module);
    if !state.idle_inited {
        return;
    }
    state.idle_inited = false;
    super::jet::set_locomotor_goal_none(list, object, module);
    ai_mut(list, object, module).current_victim = INVALID_ID;
}

/// `AIAttackSquadState::update`: an attack going on carries on. Otherwise the
/// next victim (a crate to pick up is never found), or the state ends.
fn update_squad(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if hunt(list, object, module).attack.is_some() {
        if attack_step(list, ctx, object, module)? == Step::Continue {
            return Ok(());
        }
        end_attack(list, ctx, object, module)?;
        // The sub-machine's transition happened in this update, so its idle
        // state is seen at once.
    }
    super::check_for_crate_to_pickup(list, object, module);
    let Some(victim) = choose_victim(list, ctx, object, module)? else {
        return leave(list, ctx, object, module);
    };
    hunt(list, object, module).goal = list.objects[victim].id;
    enter_attack(list, ctx, object, module)
}

/// The state's success or failure: on to the outer machine's idle.
fn leave(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    on_exit(list, ctx, object, module)?;
    enter_idle(list, ctx, object, module);
    Ok(())
}
