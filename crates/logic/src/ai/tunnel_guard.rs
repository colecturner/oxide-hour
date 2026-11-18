// Based on EA's AITNGuard.cpp and .h, AIStates.cpp and AIUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AITunnelNetworkGuardState` with its `AITNGuardMachine`: the unit goes into
//! the nearest of its player's tunnels and waits, and comes out by the tunnel
//! nearest whatever attacks the network. A crate the unit made sends its idle
//! state through the crate state, which never finds the crate and ends. `m_scanForEnemy` is never set by the original
//! (only left uninitialized and cleared), so `TunnelNetworkScan` is taken not to
//! run. A goal taken by an enemy ends the return, as the guard's machine is
//! locked against the attack `AIEnterState` would start.

use super::ai_mut;
use super::attack::{attack_step, exit_attack, is_immobile, is_out_of_ammo, on_enter, Step};
use super::guard::{guard, has_attacked_me};
use super::hunt::{set_team_target_object, team_target_object};
use super::jet::intercept_command;
use super::moving::{
    begin_enter, clear_enter, ending_move, enter_idle, exit_state_to_clear, machine, new_move_to,
    update_enter_move, wake_up_now, EnterStatus,
};
use crate::contain::{
    exit_object_in_a_hurry, is_exit_busy, player_tunnel_nemesis, relationship,
    update_player_tunnel_nemesis,
};
use crate::game_logic::is_kind_of;
use crate::module::{
    AiCommand, AiStateId, CommandSource, GuardExit, GuardMode, GuardStage, GuardState, ModuleState,
};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID};
use crate::player::Relationship;
use crate::upgrade::controlling_player;
use std::io;

/// `aiGuardTunnelNetwork`, through `aiDoCommand`, then
/// `privateGuardTunnelNetwork`: a unit that is not `isMobile` (immobile, or
/// disabled in any way) and a projectile ignore it
/// (`ea-AIUpdate.cpp:4074-4078`). The machine is cleared and enters
/// `AI_GUARD_TUNNEL_NETWORK`.
pub fn ai_guard_tunnel_network(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    mode: GuardMode,
    source: CommandSource,
) -> io::Result<()> {
    // `aiDoCommand`'s gate: the dead and a computer player's sleeping units
    // refuse (`ea-AIUpdate.cpp:2596-2629`).
    if !super::face::allowed_to_respond(list, ctx, object, module, source)
        || intercept_command(
            list,
            ctx,
            object,
            module,
            AiCommand::GuardTunnelNetwork(mode),
            source,
        )?
    {
        return Ok(());
    }
    super::guard::clear_retaliation_for_guard(list, ctx, object, module)?;
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_immobile(list, ctx, object)
        || list.objects[object].disabled_mask != 0
        || is_kind_of(thing, "PROJECTILE")
    {
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    wake_up_now(list, ctx, object, module);
    ai_mut(list, object, module).last_command_source = source;
    let move_to = new_move_to(list, object, module, [0.0; 3], true);
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::Guard(Box::new(GuardState {
        target_to_guard: INVALID_ID,
        area: None,
        position: [0.0; 3],
        nemesis: INVALID_ID,
        mode,
        stage: GuardStage::Return,
        next_scan_time: 0,
        guardee_pos: [0.0; 3],
        move_to,
        attack: None,
        exit: GuardExit::default(),
        tunnel_network: true,
        enter_goal: INVALID_ID,
        retaliate: false,
    }));
    // AITunnelNetworkGuardState::onEnter: initDefaultState, then setState of
    // AI_GUARD_RETURN, whose value is AI_TN_GUARD_RETURN's.
    let first = enter_stage(list, ctx, object, module)?;
    let mut step = transitions(list, ctx, object, module, first)?;
    if step != Step::Failure {
        step = set_stage(list, ctx, object, module, GuardStage::Return)?;
    }
    if step != Step::Continue {
        leave(list, ctx, object, module)?;
    }
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// The state's success or failure: on to the outer machine's idle.
fn leave(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    exit_stage(list, ctx, object, module)?;
    enter_idle(list, ctx, object, module);
    Ok(())
}

/// `findBestTunnel`: the nearest of the player's tunnels.
fn find_best_tunnel(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    pos: [f32; 3],
) -> Option<usize> {
    let tunnels = ctx.players.players[player].tunnel_system.as_ref()?;
    let mut best: Option<(usize, f32)> = None;
    for &id in &tunnels.tunnel_ids {
        let Some(tunnel) = list.find(id) else {
            continue;
        };
        let at = list.objects[tunnel].position;
        let dist_sqr = (at[0] - pos[0]).powi(2) + (at[1] - pos[1]).powi(2);
        if best.is_none_or(|(_, b)| dist_sqr < b) {
            best = Some((tunnel, dist_sqr));
        }
    }
    best.map(|(tunnel, _)| tunnel)
}

fn set_nemesis(list: &mut ObjectList, object: usize, module: usize, target: usize) {
    let id = list.objects[target].id;
    guard(list, object, module).nemesis = id;
}

/// `AITNGuardMachine::lookForInnerTarget`: the team's common target, the
/// network's nemesis, what a tunnel is attacking, or an enemy that hit a tunnel
/// lately, which becomes the team's target and the network's nemesis. Damage
/// with no effect is not noted, so needs no check.
fn look_for_inner_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let team = list.objects[object].team;
    if ctx.teams.prototypes[ctx.teams.teams[team].prototype]
        .template
        .attack_common_target
    {
        if let Some(victim) = team_target_object(list, ctx, team) {
            set_nemesis(list, object, module, victim);
            return Ok(true);
        }
    }
    let player = controlling_player(list, ctx, object);
    let Some(tunnels) = ctx.players.players[player].tunnel_system.as_ref() else {
        return Ok(false);
    };
    let tunnel_ids = tunnels.tunnel_ids.clone();
    if let Some(nemesis) = player_tunnel_nemesis(list, ctx, player) {
        set_nemesis(list, object, module, nemesis);
        return Ok(true);
    }
    for id in tunnel_ids {
        let Some(tunnel) = list.find(id) else {
            continue;
        };
        // `getAI()->getGoalObject()`, the machine's goal object: an attack
        // the tunnel's own weapon makes keeps its victim in its state
        // (`machine_goal_object`).
        let goal = crate::pathfind::ai_module(list, tunnel)
            .filter(|&m| {
                matches!(&list.objects[tunnel].modules[m].state,
                    ModuleState::Ai(state) if state.machine.is_some())
            })
            .map(|m| crate::ai::machine_goal_object(list, tunnel, m));
        if let Some(victim) = goal.and_then(|goal| list.find(goal)) {
            if relationship(list, ctx, object, victim) == Relationship::Enemies {
                set_nemesis(list, object, module, victim);
                return Ok(true);
            }
        }
        let Some(body) = crate::body::active_body_data(&list.objects[tunnel]) else {
            continue;
        };
        if body
            .last_damage_timestamp
            .wrapping_add(ctx.ai_data.guard_enemy_scan_rate)
            <= ctx.frame
        {
            continue;
        }
        let Some(attacker) = list.find(body.last_damage_source) else {
            continue;
        };
        if relationship(list, ctx, object, attacker) != Relationship::Enemies {
            continue;
        }
        // `ATTACK_TUNNEL_NETWORK_GUARD`: a guard inside a tunnel need not
        // be in range of the attacker from where it sits.
        if super::mood::is_able_to_attack_specific_object_as_tunnel_guard(
            list,
            ctx,
            object,
            attacker,
            CommandSource::Ai,
        )? {
            set_nemesis(list, object, module, attacker);
            set_team_target_object(list, ctx, team, Some(attacker));
            update_player_tunnel_nemesis(list, ctx, player, attacker);
            return Ok(true);
        }
    }
    Ok(false)
}

/// The states' transitions, on success and on failure.
fn next_stage(stage: GuardStage, step: Step) -> GuardStage {
    let success = step == Step::Success;
    match stage {
        GuardStage::Return if success => GuardStage::Idle,
        GuardStage::Return => GuardStage::Inner,
        GuardStage::Idle if success => GuardStage::Inner,
        GuardStage::Idle => GuardStage::Return,
        GuardStage::Inner => GuardStage::Outer,
        GuardStage::Outer => GuardStage::GetCrate,
        GuardStage::GetCrate | GuardStage::AttackAggressor => GuardStage::Return,
    }
}

/// `friend_checkForTransitions`: a state that ended goes on to its next, and the
/// return and inner states look for an attacker.
fn transitions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    step: Step,
) -> io::Result<Step> {
    let base = list.transition_depth;
    let result = transitions_from(list, ctx, object, module, step, base);
    list.transition_depth = base;
    result
}

/// Each step is one nested check of the shared depth, entered inside the
/// one before; the next stage's entering (and any machine it sets) runs
/// at that depth.
fn transitions_from(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    mut step: Step,
    base: u32,
) -> io::Result<Step> {
    for depth in base + 1..crate::ai::attack::MAX_TRANSITION_DEPTH {
        list.transition_depth = depth;
        let stage = guard(list, object, module).stage;
        let next = if step == Step::Continue {
            let notices = matches!(stage, GuardStage::Inner | GuardStage::Return);
            if !notices || !has_attacked_me(list, ctx, object)? {
                return Ok(Step::Continue);
            }
            GuardStage::AttackAggressor
        } else {
            next_stage(stage, step)
        };
        exit_stage(list, ctx, object, module)?;
        guard(list, object, module).stage = next;
        step = enter_stage(list, ctx, object, module)?;
    }
    Ok(Step::Failure)
}

/// `internalSetState`.
fn set_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    stage: GuardStage,
) -> io::Result<Step> {
    exit_stage(list, ctx, object, module)?;
    guard(list, object, module).stage = stage;
    let step = enter_stage(list, ctx, object, module)?;
    transitions(list, ctx, object, module, step)
}

/// The attack of a state: it gives up at the end of the chase, and anything but
/// its going on is success.
fn enter_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let give_up_frame = ctx.frame + ctx.ai_data.guard_chase_unit_frames;
    let state = guard(list, object, module);
    state.exit = GuardExit {
        give_up_frame,
        expires: true,
        ..GuardExit::default()
    };
    let nemesis = state.nemesis;
    Ok(match on_enter(list, ctx, object, module, nemesis)? {
        Step::Continue => Step::Continue,
        _ => Step::Success,
    })
}

/// The stage's `onEnter`.
fn enter_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let now = ctx.frame;
    let data = ctx.ai_data;
    let state = guard(list, object, module);
    let (stage, nemesis, mode) = (state.stage, state.nemesis, state.mode);
    match stage {
        GuardStage::Inner | GuardStage::Outer => {
            if stage == GuardStage::Outer && mode == GuardMode::WithoutPursuit {
                return Ok(Step::Success);
            }
            if list.find(nemesis).is_none() {
                return Ok(Step::Success);
            }
            enter_attack(list, ctx, object, module)
        }
        GuardStage::AttackAggressor => {
            let source = crate::body::last_damage_source(&list.objects[object]);
            if source != INVALID_ID {
                guard(list, object, module).nemesis = source;
            }
            let nemesis = guard(list, object, module).nemesis;
            let Some(target) = list.find(nemesis) else {
                return Ok(Step::Success);
            };
            let player = controlling_player(list, ctx, object);
            update_player_tunnel_nemesis(list, ctx, player, target);
            enter_attack(list, ctx, object, module)
        }
        GuardStage::Return => {
            let rate = data.guard_enemy_return_scan_rate as i32;
            guard(list, object, module).next_scan_time =
                now + ctx.random.inclusive_i32(0, rate) as u32;
            if list.objects[object].contained_by.is_some() {
                return Ok(Step::Success);
            }
            let team = list.objects[object].team;
            if let Some(victim) = team_target_object(list, ctx, team) {
                set_nemesis(list, object, module, victim);
                return Ok(Step::Failure);
            }
            let player = controlling_player(list, ctx, object);
            let position = list.objects[object].position;
            let Some(tunnel) = find_best_tunnel(list, ctx, player, position) else {
                return Ok(Step::Failure);
            };
            let id = list.objects[tunnel].id;
            machine(list, object, module).goal_object = id;
            guard(list, object, module).enter_goal = id;
            match begin_enter(list, ctx, object, module, tunnel)? {
                Some(move_to) => {
                    guard(list, object, module).move_to = move_to;
                    Ok(Step::Continue)
                }
                None => Ok(Step::Failure),
            }
        }
        GuardStage::Idle => {
            let rate = data.guard_enemy_scan_rate as i32;
            guard(list, object, module).next_scan_time =
                now + ctx.random.inclusive_i32(0, rate) as u32;
            machine(list, object, module).goal_object = INVALID_ID;
            Ok(Step::Continue)
        }
        // AITNGuardPickUpCrateState::onEnter: checkForCrateToPickup finds
        // no crate, so we're done.
        GuardStage::GetCrate => {
            super::check_for_crate_to_pickup(list, object, module);
            Ok(Step::Success)
        }
    }
}

/// The stage's `onExit`.
pub(super) fn exit_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let state = guard(list, object, module);
    let (stage, attacking) = (state.stage, state.attack.is_some());
    if attacking {
        exit_attack(list, ctx, object, module)?;
        guard(list, object, module).attack = None;
    }
    match stage {
        GuardStage::AttackAggressor => {
            let team = list.objects[object].team;
            set_team_target_object(list, ctx, team, None);
        }
        GuardStage::Return => {
            clear_enter(ai_mut(list, object, module));
            ending_move(ai_mut(list, object, module));
        }
        GuardStage::Inner | GuardStage::Outer | GuardStage::Idle | GuardStage::GetCrate => {}
    }
    Ok(())
}

/// The attack's update, with `TunnelNetworkExitConditions::shouldExit`.
fn update_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let now = ctx.frame;
    let state = guard(list, object, module);
    if state.attack.is_none() || now >= state.exit.give_up_frame {
        return Ok(Step::Success);
    }
    attack_step(list, ctx, object, module)
}

/// What a state's update asks of its machine.
enum Status {
    Step(Step),
    Sleep(u32),
}

/// The stage's `update`.
fn update_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Status> {
    let now = ctx.frame;
    let data = ctx.ai_data;
    let stage = guard(list, object, module).stage;
    let team = list.objects[object].team;
    let player = controlling_player(list, ctx, object);
    Ok(match stage {
        GuardStage::Inner => {
            let nemesis = guard(list, object, module).nemesis;
            let nemesis = list.find(nemesis);
            let victim = team_target_object(list, ctx, team);
            match (nemesis, victim) {
                (None, Some(victim)) => {
                    set_nemesis(list, object, module, victim);
                    guard(list, object, module).exit.give_up_frame =
                        now + data.guard_chase_unit_frames;
                    return Ok(Status::Step(Step::Continue));
                }
                (None, None) => {
                    if let Some(nemesis) = player_tunnel_nemesis(list, ctx, player) {
                        set_nemesis(list, object, module, nemesis);
                        guard(list, object, module).exit.give_up_frame =
                            now + data.guard_chase_unit_frames;
                        return Ok(Status::Step(Step::Continue));
                    }
                }
                (Some(nemesis), Some(victim)) if nemesis != victim => {
                    update_player_tunnel_nemesis(list, ctx, player, nemesis);
                    set_nemesis(list, object, module, victim);
                }
                _ => {}
            }
            Status::Step(update_attack(list, ctx, object, module)?)
        }
        GuardStage::Outer => {
            let state = guard(list, object, module);
            let goal = state.attack.as_ref().map_or(INVALID_ID, |a| a.goal);
            let nemesis = state.nemesis;
            let common = ctx.teams.prototypes[ctx.teams.teams[team].prototype]
                .template
                .attack_common_target;
            if list.find(goal).is_none() && list.find(nemesis).is_none() && common {
                let Some(victim) = team_target_object(list, ctx, team) else {
                    return Ok(Status::Step(Step::Failure));
                };
                let id = list.objects[victim].id;
                if guard(list, object, module).attack.is_some() {
                    exit_attack(list, ctx, object, module)?;
                }
                return Ok(Status::Step(on_enter(list, ctx, object, module, id)?));
            }
            Status::Step(update_attack(list, ctx, object, module)?)
        }
        GuardStage::AttackAggressor => {
            // `AITNGuardAttackAggressorState::update` refreshes the tunnel
            // system's nemesis only when `m_attackState->getMachine()
            // ->getCurrentStateID() == AttackStateMachine::FIRE_WEAPON`
            // (`AITNGuard.cpp:842`). `getMachine()` is the state's own
            // machine, this guard machine, whose current state here is
            // `AI_TN_GUARD_ATTACK_AGGRESSOR` (5005), never `FIRE_WEAPON` (3);
            // so the nemesis is never refreshed from this state, and the
            // one remembered expires `4*LOGICFRAMES_PER_SECOND` after it was
            // last set elsewhere.
            Status::Step(update_attack(list, ctx, object, module)?)
        }
        GuardStage::Return => {
            if let Some(victim) = team_target_object(list, ctx, team) {
                set_nemesis(list, object, module, victim);
                return Ok(Status::Step(Step::Failure));
            }
            if let Some(nemesis) = player_tunnel_nemesis(list, ctx, player) {
                set_nemesis(list, object, module, nemesis);
                return Ok(Status::Step(Step::Failure));
            }
            let goal = guard(list, object, module).enter_goal;
            Status::Step(match update_enter_move(list, ctx, object, module, goal)? {
                EnterStatus::Going => Step::Continue,
                EnterStatus::Ended | EnterStatus::AttackGoal(..) => Step::Success,
            })
        }
        GuardStage::Idle => {
            let next = guard(list, object, module).next_scan_time;
            if now < next {
                return Ok(Status::Sleep(next - now));
            }
            let next = now + data.guard_enemy_scan_rate;
            guard(list, object, module).next_scan_time = next;
            machine(list, object, module).goal_object = INVALID_ID;
            // A crate this unit made: `setState(AI_TN_GUARD_GET_CRATE)`,
            // whose entering finds none and returns to the tunnel
            // (`AITNGuard.cpp:700-704`). The sleep is the idle state's own
            // scan time, drawn again if it was entered anew.
            if super::ai(list, object, module).crate_created != INVALID_ID {
                set_stage(list, ctx, object, module, GuardStage::GetCrate)?;
                // `updateStateMachine` ignores a sleep from an update that
                // changed the current state and continues instead, so the
                // new state runs at once (`ea-StateMachine.cpp:446-455`).
                // Back in this idle state, the sleep stands, to its newly
                // drawn scan time.
                let state = guard(list, object, module);
                if state.stage != GuardStage::Idle {
                    return Ok(Status::Step(Step::Continue));
                }
                return Ok(Status::Sleep(state.next_scan_time.saturating_sub(now)));
            }
            if look_for_inner_target(list, ctx, object, module)? {
                let nemesis = guard(list, object, module).nemesis;
                let Some(nemesis) = list.find(nemesis) else {
                    return Ok(Status::Sleep(0));
                };
                if list.objects[object].contained_by.is_some() {
                    let position = list.objects[nemesis].position;
                    let Some(tunnel) = find_best_tunnel(list, ctx, player, position) else {
                        return Ok(Status::Step(Step::Failure));
                    };
                    if !is_exit_busy(list, ctx, tunnel)? {
                        // `exitObjectInAHurry`: the exit path is a temporary
                        // state, and this guard state stays current.
                        exit_object_in_a_hurry(list, ctx, tunnel, object)?;
                    }
                    return Ok(Status::Sleep(0));
                }
                return Ok(Status::Step(Step::Success));
            }
            let position = list.objects[object].position;
            if list.objects[object].contained_by.is_none()
                && find_best_tunnel(list, ctx, player, position).is_some()
            {
                return Ok(Status::Step(Step::Failure));
            }
            Status::Sleep(next - now)
        }
        GuardStage::GetCrate => Status::Step(Step::Success),
    })
}

/// `AITunnelNetworkGuardState::update`, with `updateStateMachine` of its machine;
/// the frames to sleep, for a state that sleeps.
pub(super) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<u32>> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_out_of_ammo(list, ctx, object) && !is_kind_of(thing, "PROJECTILE") {
        leave(list, ctx, object, module)?;
        return Ok(None);
    }
    let step = match update_stage(list, ctx, object, module)? {
        Status::Sleep(frames) if frames > 0 => return Ok(Some(frames)),
        Status::Sleep(_) => Step::Continue,
        Status::Step(step) => step,
    };
    if transitions(list, ctx, object, module, step)? != Step::Continue {
        leave(list, ctx, object, module)?;
    }
    Ok(None)
}
