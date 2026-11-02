// Based on EA's AIGuard.cpp and .h, AIStates.cpp and AIUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIGuardState` with its `AIGuardMachine`: the unit goes back to what it
//! guards, waits, attacks whatever comes near and whatever hits it, and
//! comes back. Nothing tells a unit of a crate to pick up (the machine's
//! crate state always ends), and a template that guards by entering stops
//! the map by name.

use super::attack::{attack_step, exit_attack, is_immobile, is_out_of_ammo, on_enter, Step};
use super::jet::intercept_command;
use super::mood::{adjusted_vision_range, find_guard_target, is_able_to_attack};
use super::moving::{
    ending_move, enter_idle, exit_state_to_clear, internal_move_status, internal_on_enter, machine,
    new_move_to, wake_up_now, MoveStatus,
};
use super::{ai, ai_mut};
use crate::game_logic::is_kind_of;
use crate::module::{
    AiCommand, AiStateId, CommandSource, GuardExit, GuardMode, GuardStage, GuardState, GuardTarget,
};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID};
use crate::pathfind::destination::adjust_destination;
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::physics::is_doing_ground_movement;
use crate::player::Relationship;
use std::io;

/// `friend_checkForTransitions`' limit on transitions within one call.
const MAX_TRANSITIONS: usize = 20;

/// What a guard state's update asks of its machine.
enum Status {
    Step(Step),
    Sleep(u32),
}

pub(super) fn guard(list: &mut ObjectList, object: usize, module: usize) -> &mut GuardState {
    match &mut machine(list, object, module).state {
        AiStateId::Guard(state) => state,
        _ => unreachable!("a guard"),
    }
}

/// `aiGuardPosition`, `aiGuardObject` and `aiGuardArea`, through
/// `aiDoCommand`, then their `private` forms: an immobile unit and a
/// projectile ignore it. The machine is cleared and enters `AI_GUARD`.
pub fn ai_guard(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: GuardTarget,
    mode: GuardMode,
    source: CommandSource,
) -> io::Result<()> {
    if list.objects[object].effectively_dead
        || intercept_command(
            list,
            ctx,
            object,
            module,
            AiCommand::Guard(target, mode),
            source,
        )?
    {
        return Ok(());
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_immobile(list, ctx, object) || is_kind_of(thing, "PROJECTILE") {
        return Ok(());
    }
    if let GuardTarget::Area(area) = target {
        ai_mut(list, object, module).area_to_guard = Some(area);
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    wake_up_now(list, ctx, object, module);
    ai_mut(list, object, module).last_command_source = source;
    let (position, target_to_guard, area) = match target {
        GuardTarget::Position(position) => (position, INVALID_ID, None),
        GuardTarget::Object(id) => ([0.0; 3], id, None),
        GuardTarget::Area(area) => ([0.0; 3], INVALID_ID, Some(area)),
    };
    let move_to = new_move_to(list, object, module, [0.0; 3], true);
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::Guard(Box::new(GuardState {
        target_to_guard,
        area,
        position,
        nemesis: INVALID_ID,
        mode,
        stage: GuardStage::Inner,
        next_scan_time: 0,
        guardee_pos: [0.0; 3],
        move_to,
        attack: None,
        exit: GuardExit::default(),
        tunnel_network: false,
        enter_goal: INVALID_ID,
    }));
    // AIGuardState::onEnter: initDefaultState, then setState(AI_GUARD_RETURN).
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
    on_exit(list, ctx, object, module)?;
    enter_idle(list, ctx, object, module);
    Ok(())
}

/// `AIGuardState::onExit`: the machine goes, its state exiting.
pub(super) fn on_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if guard(list, object, module).tunnel_network {
        return super::tunnel_guard::exit_stage(list, ctx, object, module);
    }
    exit_stage(list, ctx, object, module)
}

/// `AIGuardMachine::getStdGuardRange`.
fn std_guard_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<f32> {
    adjusted_vision_range(list, ctx, object, module, true)
}

/// What the unit guards from: where its object is, else its position.
fn guarded_position(list: &mut ObjectList, object: usize, module: usize) -> [f32; 3] {
    let state = guard(list, object, module);
    let (target, position) = (state.target_to_guard, state.position);
    match list.find(target) {
        Some(target) => list.objects[target].position,
        None => position,
    }
}

/// `PolygonTrigger::getCenterPoint`, on the ground.
fn area_center(ctx: &NewObjectContext<'_>, area: usize) -> Option<[f32; 3]> {
    let [x, y] = ctx.terrain?.polygon_triggers.get(area)?.center();
    Some([x, y, crate::terrain::ground_height(ctx.terrain, x, y)])
}

fn area_radius(ctx: &NewObjectContext<'_>, area: usize) -> f32 {
    ctx.terrain
        .and_then(|terrain| terrain.polygon_triggers.get(area))
        .map_or(0.0, |trigger| trigger.radius())
}

/// `AIGuardMachine::lookForInnerTarget`: the team's common target, else
/// the closest enemy in range of what is guarded. An area is only searched
/// shortly after objects move in or out of any.
fn look_for_inner_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    if !is_able_to_attack(list, ctx, object)? {
        return Ok(false);
    }
    let team = list.objects[object].team;
    if ctx.teams.prototypes[ctx.teams.teams[team].prototype]
        .template
        .attack_common_target
    {
        if let Some(victim) = super::hunt::team_target_object(list, ctx, team) {
            guard(list, object, module).nemesis = list.objects[victim].id;
            return Ok(true);
        }
    }
    if ctx.things.templates[list.objects[object].template].enter_guard {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a guard's search for something to enter is not ported",
        ));
    }
    let mut pos = guarded_position(list, object, module);
    let mut range = std_guard_range(list, ctx, object, module)?;
    let state = guard(list, object, module);
    let (area, mode) = (state.area, state.mode);
    if let Some(area) = area {
        let check = list.frame_objects_changed_trigger_areas + ctx.ai_data.guard_enemy_scan_rate;
        if ctx.frame > check {
            return Ok(false);
        }
        range = area_radius(ctx, area);
        pos = area_center(ctx, area).unwrap_or(pos);
    }
    let flying_only = mode == GuardMode::FlyingUnitsOnly;
    match find_guard_target(list, ctx, object, pos, range, area, flying_only)? {
        Some(target) => {
            guard(list, object, module).nemesis = list.objects[target].id;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// `hasAttackedMeAndICanReturnFire`, which forgets the attacker either way.
pub(super) fn has_attacked_me(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<bool> {
    let Some(attacker) = crate::body::clearable_last_attacker(&list.objects[object]) else {
        return Ok(false);
    };
    crate::body::clear_last_attacker(&mut list.objects[object]);
    let Some(target) = list.find(attacker) else {
        return Ok(false);
    };
    if crate::contain::relationship(list, ctx, object, target) != Relationship::Enemies
        || list.objects[target].effectively_dead
        || !is_able_to_attack(list, ctx, object)?
    {
        return Ok(false);
    }
    super::mood::is_able_to_attack_specific_object(list, ctx, object, target, CommandSource::Ai)
}

/// The states' transitions: on success and on failure.
fn next_stage(stage: GuardStage, step: Step) -> GuardStage {
    let success = step == Step::Success;
    match stage {
        GuardStage::Inner => GuardStage::Outer,
        GuardStage::Return if success => GuardStage::Idle,
        GuardStage::Return => GuardStage::Inner,
        GuardStage::Idle if success => GuardStage::Inner,
        GuardStage::Idle => GuardStage::Return,
        GuardStage::Outer => GuardStage::GetCrate,
        GuardStage::GetCrate => GuardStage::Return,
        GuardStage::AttackAggressor => GuardStage::Inner,
    }
}

/// `friend_checkForTransitions`: a state that ended goes on to its next,
/// and one that goes on looks for an attacker, if it is one that does.
fn transitions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    mut step: Step,
) -> io::Result<Step> {
    for _ in 0..MAX_TRANSITIONS {
        let stage = guard(list, object, module).stage;
        let next = if step == Step::Continue {
            let notices = matches!(
                stage,
                GuardStage::Inner | GuardStage::Return | GuardStage::Idle
            );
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

/// The attack of `AIGuardInnerState`, `AIGuardOuterState` and
/// `AIGuardAttackAggressorState`: anything but its going on is success.
fn enter_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    exit: GuardExit,
) -> io::Result<Step> {
    let state = guard(list, object, module);
    state.exit = exit;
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
    let (stage, nemesis, mode, area) = (state.stage, state.nemesis, state.mode, state.area);
    match stage {
        GuardStage::Inner => {
            if ctx.things.templates[list.objects[object].template].enter_guard {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "a guard entering its target is not ported",
                ));
            }
            let center = guarded_position(list, object, module);
            if list.find(nemesis).is_none() {
                return Ok(Step::Success);
            }
            let range = std_guard_range(list, ctx, object, module)?;
            enter_attack(
                list,
                ctx,
                object,
                module,
                GuardExit {
                    center,
                    radius_sqr: range * range,
                    give_up_frame: 0,
                    expires: false,
                },
            )
        }
        GuardStage::Outer => {
            if mode == GuardMode::WithoutPursuit {
                return Ok(Step::Success);
            }
            let mut center = guarded_position(list, object, module);
            if list.find(nemesis).is_none() {
                return Ok(Step::Success);
            }
            let mut range = adjusted_vision_range(list, ctx, object, module, false)?;
            if let Some(area) = area {
                range = range.max(area_radius(ctx, area));
                center = area_center(ctx, area).unwrap_or(center);
            }
            enter_attack(
                list,
                ctx,
                object,
                module,
                GuardExit {
                    center,
                    radius_sqr: range * range,
                    give_up_frame: now + data.guard_chase_unit_frames,
                    expires: true,
                },
            )
        }
        GuardStage::AttackAggressor => {
            let source = crate::body::last_damage_source(&list.objects[object]);
            if source != INVALID_ID {
                guard(list, object, module).nemesis = source;
            }
            let nemesis = guard(list, object, module).nemesis;
            if list.find(nemesis).is_none() {
                return Ok(Step::Success);
            }
            let center = guarded_position(list, object, module);
            let range = std_guard_range(list, ctx, object, module)?;
            enter_attack(
                list,
                ctx,
                object,
                module,
                GuardExit {
                    center,
                    radius_sqr: range * range,
                    give_up_frame: now + data.guard_chase_unit_frames,
                    expires: true,
                },
            )
        }
        GuardStage::Return => {
            let rate = data.guard_enemy_return_scan_rate as i32;
            guard(list, object, module).next_scan_time =
                now + ctx.random.inclusive_i32(0, rate) as u32;
            let mut goal = guarded_position(list, object, module);
            if let Some(center) = area.and_then(|area| area_center(ctx, area)) {
                goal = center;
            }
            let state = ai(list, object, module).clone();
            if is_doing_ground_movement(list, ctx, object, &state)? {
                adjust_destination(list, ctx, object, &mut goal)?;
            }
            let mut move_to = new_move_to(list, object, module, goal, true);
            internal_on_enter(list, ctx, object, module, &mut move_to)?;
            guard(list, object, module).move_to = move_to;
            Ok(Step::Continue)
        }
        GuardStage::Idle => {
            // AIGuardPickUpCrateState::onEnter's scan rate draw is its own.
            let rate = data.guard_enemy_scan_rate as i32;
            guard(list, object, module).next_scan_time =
                now + ctx.random.inclusive_i32(0, rate) as u32;
            Ok(Step::Continue)
        }
        // checkForCrateToPickup: no crate, so we're done.
        GuardStage::GetCrate => Ok(Step::Success),
    }
}

/// The stage's `onExit`.
fn exit_stage(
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
        GuardStage::Inner | GuardStage::AttackAggressor => {
            let team = list.objects[object].team;
            super::hunt::set_team_target_object(list, ctx, team, None);
        }
        GuardStage::Return => ending_move(ai_mut(list, object, module)),
        GuardStage::Outer | GuardStage::Idle | GuardStage::GetCrate => {}
    }
    Ok(())
}

/// `ExitConditions::shouldExit`.
fn should_exit(list: &mut ObjectList, now: u32, object: usize, module: usize) -> bool {
    let state = guard(list, object, module);
    let Some(attack) = state.attack.as_ref() else {
        return false;
    };
    let goal = attack.goal;
    let exit = state.exit;
    let Some(goal) = list.find(goal) else {
        return true;
    };
    if exit.expires && now >= exit.give_up_frame {
        return true;
    }
    let [x, y, _] = list.objects[goal].position;
    let (dx, dy) = (x - exit.center[0], y - exit.center[1]);
    dx * dx + dy * dy > exit.radius_sqr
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
    match stage {
        GuardStage::Inner | GuardStage::Outer | GuardStage::AttackAggressor => {
            if guard(list, object, module).attack.is_none() {
                return Ok(Status::Step(Step::Success));
            }
            let target = guard(list, object, module).target_to_guard;
            if let Some(target) = list.find(target) {
                let position = list.objects[target].position;
                guard(list, object, module).exit.center = position;
            }
            if stage == GuardStage::Outer {
                let goal = guard(list, object, module)
                    .attack
                    .as_ref()
                    .map_or(INVALID_ID, |a| a.goal);
                if let Some(goal) = list.find(goal) {
                    let position = list.objects[goal].position;
                    let center = guard(list, object, module).exit.center;
                    let d = [
                        center[0] - position[0],
                        center[1] - position[1],
                        center[2] - position[2],
                    ];
                    let range = std_guard_range(list, ctx, object, module)?;
                    if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= range * range {
                        guard(list, object, module).exit.give_up_frame =
                            now + data.guard_chase_unit_frames;
                    }
                }
            }
            if should_exit(list, now, object, module) {
                return Ok(Status::Step(Step::Success));
            }
            Ok(Status::Step(attack_step(list, ctx, object, module)?))
        }
        GuardStage::Return => {
            if now >= guard(list, object, module).next_scan_time {
                guard(list, object, module).next_scan_time =
                    now + data.guard_enemy_return_scan_rate;
                if look_for_inner_target(list, ctx, object, module)? {
                    return Ok(Status::Step(Step::Failure));
                }
            }
            Ok(Status::Step(
                match internal_move_status(list, ctx, object, module)? {
                    MoveStatus::Continue => Step::Continue,
                    MoveStatus::Arrived => Step::Success,
                    MoveStatus::Failed => Step::Failure,
                },
            ))
        }
        GuardStage::Idle => {
            let next = guard(list, object, module).next_scan_time;
            if now < next {
                return Ok(Status::Sleep(next - now));
            }
            let next = now + data.guard_enemy_scan_rate;
            guard(list, object, module).next_scan_time = next;
            if look_for_inner_target(list, ctx, object, module)? {
                return Ok(Status::Step(Step::Success));
            }
            let target = guard(list, object, module).target_to_guard;
            if let Some(target) = list.find(target) {
                let position = list.objects[target].position;
                let state = guard(list, object, module);
                let limit = 4.0 * PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F;
                let delta_x = state.guardee_pos[0] - position[0];
                let delta_y = state.guardee_pos[1] - position[1];
                if delta_x * delta_x > limit || delta_y * delta_y > limit {
                    state.guardee_pos = position;
                    return Ok(Status::Step(Step::Failure));
                }
            }
            Ok(Status::Sleep(next - now))
        }
        GuardStage::GetCrate => Ok(Status::Step(Step::Success)),
    }
}

/// `AIGuardState::update`, with `updateStateMachine` of its machine; the
/// frames to sleep, for a state that sleeps with no attacker to answer.
pub(super) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<u32>> {
    if guard(list, object, module).tunnel_network {
        return super::tunnel_guard::update(list, ctx, object, module);
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    if ai(list, object, module).jet.is_some()
        && is_out_of_ammo(list, ctx, object)
        && !is_kind_of(thing, "PROJECTILE")
        && !thing.enter_guard
    {
        leave(list, ctx, object, module)?;
        return Ok(None);
    }
    let step = match update_stage(list, ctx, object, module)? {
        Status::Sleep(frames) if frames > 0 => {
            if has_attacked_me(list, ctx, object)? {
                let step = set_stage(list, ctx, object, module, GuardStage::AttackAggressor)?;
                if step != Step::Continue {
                    leave(list, ctx, object, module)?;
                }
                return Ok(None);
            }
            return Ok(Some(frames));
        }
        Status::Sleep(_) => Step::Continue,
        Status::Step(step) => step,
    };
    if transitions(list, ctx, object, module, step)? != Step::Continue {
        leave(list, ctx, object, module)?;
    }
    Ok(None)
}
