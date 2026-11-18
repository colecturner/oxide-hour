// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// Locomotor.cpp, AI.cpp and PhysicsUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIUpdateInterface::update` for an idle unit: its state machine in the
//! idle state, then its locomotor holding it where it is. What an idle
//! unit does on finding something to do (fleeing a repulsor, attacking
//! a mood target), a turret's idle scan and dying are not ported; a
//! move only as far as waiting for its path ([`moving`]).
pub mod attack;
pub mod base_defense;
pub mod chase;
pub mod chinook;
pub mod combat_drop;
pub mod deliver;
pub mod deploy;
pub mod docking;
pub mod dozer;
pub mod evacuate;
pub mod face;
pub mod group;
pub mod guard;
pub mod hack;
pub mod hunt;
pub mod jet;
pub mod locomotion;
pub mod missile;
pub mod mood;
pub mod moving;
pub mod skirmish_build;
pub mod supply;
pub mod supply_placement;
pub mod tunnel_guard;
pub mod wander;

use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::locomotor::{
    surface, Locomotor, DONUT_TIME_DELAY_FRAMES, IS_BRAKING, MAINTAIN_POS_IS_VALID,
    NO_SLOW_DOWN_AS_APPROACHING_DEST, PRECISE_Z_POS, ULTRA_ACCURATE,
};
use crate::module::{
    AiCommand, AiState, AiStateId, AssaultMember, AttackIdleMachine, CommandSource,
    LocomotorGoalType, ModuleKind, ModuleState, SupplyTruckState, Turret, TurretState,
    FAST_AS_POSSIBLE, IDLE_COUNTDOWN_DELAY, WEAPONSET_MINE_CLEARING_DETAIL,
};
use crate::object::{
    set_position, set_weapon_set_flag, NewObjectContext, ObjectList, INVALID_ID, LAYER_GROUND,
    LAYER_WALL, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{closest_object, objects_in_range_of_position_2d};
use crate::pathfind::{
    goal_position, queue_for_path, remove_goal, update_goal, PATHFIND_CELL_SIZE_F,
};
use crate::physics::{
    is_doing_ground_movement, physics_module, relative_angle_2d, APPLY_FRICTION2D_WHEN_AIRBORNE,
    STICK_TO_GROUND,
};
use crate::player::{PlayerType, Relationship};
use crate::properties::DISABLED_HELD;
use crate::terrain::ground_height;
use crate::update::{UpdateRef, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data};
use crate::weapon::compute_bonus;
use iron_dunes_data::locomotor::{
    LocomotorStore, LocomotorTemplate, APPEARANCE_NAMES, BEHAVIOR_Z_NAMES,
};
use iron_dunes_data::module::{
    DozerAiUpdateModuleData, ModuleData, RailedTransportAiUpdateModuleData,
    WorkerAiUpdateModuleData,
};
use iron_dunes_data::thing::GEOMETRY_NAMES;
use iron_dunes_map::map_object::normalize_angle;
use std::io;

/// `OBJECT_STATUS_AIRBORNE_TARGET`, `OBJECT_STATUS_STEALTHED` and
/// `OBJECT_STATUS_IS_USING_ABILITY`.
pub(crate) const OBJECT_STATUS_AIRBORNE_TARGET: u128 = 1 << 7;
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
/// `OBJECT_STATUS_REPULSOR`, `DETECTED` and `DISGUISED`.
pub(crate) const OBJECT_STATUS_REPULSOR: u128 = 1 << 9;
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;
const OBJECT_STATUS_DISGUISED: u128 = 1 << 43;
const OBJECT_STATUS_IS_USING_ABILITY: u128 = 1 << 24;
/// `OBJECT_STATUS_IS_ATTACKING`.
const OBJECT_STATUS_IS_ATTACKING: u128 = 1 << 23;

/// The disabled types under which an AI's turrets and mood targeting
/// rest: hacked, EMP, paralyzed, unmanned and subdued.
const DISABLED_STOPS_TARGETING: u32 = 1 << 1 | 1 << 2 | 1 << 4 | 1 << 5 | 1 << 10;

/// `AI_SLEEP`, the attitude that ignores everything while idle.
const AI_SLEEP: i32 = -2;
/// `AI_PASSIVE`.
const AI_PASSIVE: i32 = -1;

/// `AAS_Idle`.
const AAS_IDLE: u32 = 0x01;

/// `EXTRA_FRIC`, an ultra-accurate locomotor's extra friction.
const EXTRA_FRIC: f32 = 0.5;

/// `MOTIVE_FRAMES`: a third of a second.
const MOTIVE_FRAMES: u32 = 10;

pub(crate) fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

pub(crate) fn ai(list: &ObjectList, object: usize, module: usize) -> &AiState {
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

/// `isIdle`, virtually dispatched, as of now: a landed Chinook asks its
/// container whether anyone wants to enter or leave it at the time of the
/// call (`ChinookAIUpdate::isIdle`, `OpenContain::hasObjectsWantingToEnterOrExit`),
/// not as of its own last update.
pub(crate) fn is_idle_now(list: &ObjectList, object: usize, module: usize) -> bool {
    let state = ai(list, object, module);
    if state.chinook == Some(crate::module::ChinookFlightStatus::Landed) {
        let waiting = chinook::has_objects_wanting_to_enter_or_exit(list, object);
        return state.is_idle_with_waiting(waiting);
    }
    state.is_idle()
}

/// `AIUpdateInterface::checkForCrateToPickup`: it clears the crate it was
/// told of before looking it up (`m_crateCreated = INVALID_ID` comes first,
/// `ea-AIUpdate.cpp:900-918`), so it never finds one; only the clearing is
/// observable.
pub(crate) fn check_for_crate_to_pickup(list: &mut ObjectList, object: usize, module: usize) {
    ai_mut(list, object, module).crate_created = INVALID_ID;
}

pub(crate) fn ai_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut AiState {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

pub(crate) fn template<'a>(
    ctx: &NewObjectContext<'a>,
    locomotor: &Locomotor,
) -> &'a LocomotorTemplate {
    ctx.locomotors
        .templates
        .get(&locomotor.template)
        .expect("a locomotor's template")
}

/// [`crate::trace`]'s AI line: the machine state, victim, command source
/// and current weapon. `None` when the object is not traced.
fn trace_text(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Option<String> {
    if !crate::trace::wants(ctx.frame, list.objects[object].id) {
        return None;
    }
    let state = ai(list, object, module);
    let mut machine = state
        .machine
        .as_ref()
        .map(|m| format!("{:?} temp {:?}", m.state, m.temporary))
        .unwrap_or_default();
    machine.truncate(2000);
    Some(format!(
        "{} pos {:?} in {:?} stuck {} waiting {} path {} victim {:?} source {:?} weapon {} {}",
        String::from_utf8_lossy(&ctx.things.templates[list.objects[object].template].name),
        list.objects[object].position,
        list.objects[object]
            .contained_by
            .map(|c| list.objects[c].id),
        state.is_blocked_and_stuck,
        state.waiting_for_path,
        state.path.is_some(),
        state.current_victim,
        state.last_command_source,
        list.objects[object].weapon_set.current,
        machine
    ))
}

/// `AIUpdateInterface::update`, traced before and (when it changed) after.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if !crate::trace::enabled() {
        return update_untraced(list, ctx, object, module);
    }
    let id = list.objects[object].id;
    let before = trace_text(list, ctx, object, module);
    if let Some(text) = &before {
        crate::trace_obj!(ctx.frame, id, "ai before {text}");
    }
    let result = update_untraced(list, ctx, object, module);
    if let Some(object) = list.find(id) {
        let after = trace_text(list, ctx, object, module);
        if after.is_some() && after != before {
            crate::trace_obj!(ctx.frame, id, "ai after {}", after.unwrap_or_default());
        }
    }
    result
}

/// `AIUpdateInterface::update` of the base module: the state machine
/// (only its idle state is ported), the turrets unless the object is
/// dead or disabled from targeting, then the locomotor.
/// Units sleep for as long as each part allows. No path is queued or
/// completed as a game starts, and no AI is dead yet (dying does not
/// mark it).
fn update_untraced(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let mut sleep = UPDATE_SLEEP_FOREVER;
    if let Some(frames) = update_state_machine(list, ctx, object, module)? {
        sleep = sleep.min(frames);
    } else {
        sleep = UPDATE_SLEEP_NONE;
    }
    if ai(list, object, module).movement_complete {
        complete_movement(list, ctx, object, module)?;
    }
    let queue_frame = ai(list, object, module).queue_for_path_frame;
    if queue_frame != 0 {
        if ctx.frame >= queue_frame {
            let id = list.objects[object].id;
            crate::pathfind::queue_for_path(list, id);
            ai_mut(list, object, module).queue_for_path_frame = 0;
        } else {
            sleep = sleep.min(queue_frame - ctx.frame);
        }
    }
    let o = &list.objects[object];
    if !o.effectively_dead && o.disabled_mask & DISABLED_STOPS_TARGETING == 0 {
        for slot in 0..2 {
            if ai(list, object, module).turrets[slot].is_some() {
                sleep = sleep.min(update_turret(list, ctx, object, module, slot)?);
            }
        }
    }
    // Must be outside of the state machine's update, to avoid corrupting
    // it. Dead things do not sleep at all, but do not stay dead for long.
    let state = ai_mut(list, object, module);
    if state.is_ai_dead && state.machine.as_ref().map(|m| &m.state) != Some(&AiStateId::Dead) {
        // Yikes! If it is not interruptible, and it dies, what then? (MSB)
        moving::exit_state_to_clear(list, ctx, object, module)?;
        let state = ai_mut(list, object, module);
        let machine = state.machine.as_mut().expect("a machine");
        machine.goal_position = [0.0; 3];
        machine.goal_object = INVALID_ID;
        machine.goal_path.clear();
        machine.sleep_till = 0;
        machine.state = AiStateId::Dead;
        // `AIDeadState::onEnter`: dying objects are never firing or moving
        // (`ea-AIStates.cpp:1484-1507`), but `DYING`: the pristine bones the
        // logic asks of a dead rider come from his dying state
        // (g6-airforce-6ffa: a ranger killed under his opening chute).
        let mut clear = crate::art::condition_bit("MOVING");
        for name in [
            "USING_WEAPON_",
            "FIRING_",
            "BETWEEN_FIRING_SHOTS_",
            "RELOADING_",
            "PREATTACK_",
        ] {
            for slot in ["A", "B", "C"] {
                clear |= crate::art::condition_bit(&format!("{name}{slot}"));
            }
        }
        let o = &mut list.objects[object];
        o.module_conditions = (o.module_conditions & !clear) | crate::art::condition_bit("DYING");
        // It then calls `notifyOfObjectCreationOrDestruction`
        // (`ea-AIStates.cpp:1508`), so unit-count conditions count again
        // this frame rather than keep the answer they cached.
        list.frame_object_count_changed = ctx.frame;
        sleep = UPDATE_SLEEP_NONE;
    }
    Ok(sleep.min(do_locomotor(list, ctx, object, module)?))
}

/// `markAsDead`: effectively dead, awake at once so that its animation
/// plays promptly.
pub(crate) fn mark_as_dead(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    ai_mut(list, object, module).is_ai_dead = true;
    list.objects[object].effectively_dead = true;
    moving::wake_up_now(list, ctx, object, module);
}

/// `AIUpdateInterface::transferAttack` of every object with AI: its victim,
/// its machine's goal object (with its goal position), which for an attack
/// state of that machine is the attack's goal, and its turrets' targets.
pub(crate) fn transfer_attack(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    from: crate::object::ObjectId,
    to: crate::object::ObjectId,
) {
    let new_target = list.find(to);
    let new_position = list.find(to).map(|t| list.objects[t].position);
    let slots: Vec<usize> = list.slots().collect();
    for object in slots {
        if !list.is_live(object) {
            continue;
        }
        let Some(module) = crate::pathfind::ai_module(list, object) else {
            continue;
        };
        let state = ai_mut(list, object, module);
        if state.current_victim == from {
            state.current_victim = to;
        }
        if let Some(machine) = state.machine.as_mut() {
            if machine.goal_object == from {
                machine.goal_object = to;
                if let Some(position) = new_position {
                    machine.goal_position = position;
                }
            }
            // An `AIAttackState` of the AI's own machine attacks that
            // machine's goal object, which the port keeps as the attack's
            // goal; `AIAttackState::update` hands the new one to its attack
            // sub-machine, so the attack goes on at what replaced the victim
            // (a GLA building's rebuild hole, say).
            if let AiStateId::Attack(attack) = &mut machine.state {
                if attack.goal == from {
                    attack.goal = to;
                    if let Some(position) = new_position {
                        machine.goal_position = position;
                    }
                }
            }
        }
        for slot in 0..2 {
            let targets_it = ai(list, object, module).turrets[slot]
                .as_ref()
                .is_some_and(|t| t.target == from);
            if targets_it {
                // `setTurretTargetObject(i, newTarget, TRUE)`.
                set_turret_target_forced(list, ctx, object, module, slot, new_target, true);
            }
        }
    }
}

/// `AIDeadState::update`: no goal, effectively dead still whatever heals
/// it, and an infantry slowing quickly (to 4% of its speed over a second).
/// The model conditions are the drawable's.
fn dead_update(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, module: usize) {
    jet::set_locomotor_goal_none(list, object, module);
    list.objects[object].effectively_dead = true;
    if !is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "INFANTRY",
    ) {
        return;
    }
    if let Some(p) = physics_module(list, ctx, object) {
        let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state else {
            unreachable!("a physics module");
        };
        const FACTOR: f32 = 0.8;
        let vel = locomotion::velocity_magnitude(physics);
        locomotion::scrub_velocity_2d(physics, vel * FACTOR);
    }
}

/// `AIUpdateInterface::update` once the machine has completed a move:
/// no path is queued, the path is destroyed (no longer waited for, nor
/// an attack path) and the locomotor has no goal. The moving model
/// condition is the drawable's. A unit with a goal cell a cell or more
/// away takes its own position snapped to the grid as the goal instead;
/// either way it sets its final position (which nothing uses) and claims
/// the goal there. The move is no longer complete, and no obstacle is
/// ignored.
fn complete_movement(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let ai = ai_mut(list, object, module);
    ai.queue_for_path_frame = 0;
    // `destroyPath` (`ea-AIUpdate.cpp:1047, 2025-2036`).
    ai.path = None;
    ai.waiting_for_path = false;
    ai.is_attack_path = false;
    jet::set_locomotor_goal_none(list, object, module);
    list.objects[object].module_conditions &= !crate::art::condition_bit("MOVING");
    if let Some(mut goal) = goal_position(list, ctx, object) {
        let pos = list.objects[object].position;
        let (dx, dy) = (goal[0] - pos[0], goal[1] - pos[1]);
        if dx * dx + dy * dy >= PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F {
            goal = crate::pathfind::destination::snap_position(list, ctx, object, pos)?;
        }
        let layer = list.objects[object].layer;
        update_goal(list, ctx, object, goal, layer)?;
    }
    let ai = ai_mut(list, object, module);
    ai.movement_complete = false;
    ai.ignore_obstacle = INVALID_ID;
    Ok(())
}

fn turret(list: &mut ObjectList, object: usize, module: usize, slot: usize) -> &mut Turret {
    ai_mut(list, object, module).turrets[slot]
        .as_mut()
        .expect("a turret")
}

/// `TurretAI::updateTurretAI`: asleep, it sleeps on. Enabled, or
/// recentering, its state machine runs: asleep, it sleeps on; awake, the
/// state updates, and on success or failure moves to the next state,
/// entering it in the same frame. A state whose update changed the state
/// counts as continuing. A sleeping state sleeps the turret as long;
/// otherwise it runs next frame. A shot enables its sweep for a few
/// frames. A disabled turret sleeps forever. The turret's sounds are
/// client effects.
fn update_turret(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> io::Result<u32> {
    let now = ctx.frame;
    let t = turret(list, object, module, slot);
    if t.sleep_until != 0 && now < t.sleep_until {
        return Ok(t.sleep_until - now);
    }
    let mut sleep = UPDATE_SLEEP_FOREVER;
    // The sound flags are cleared unless the turret fires while turning
    // and its continuous fire frame (set with `m_enableSweepUntil`,
    // `now + 3` after a shot) is ahead.
    let hold = t.fires_while_turning && t.enable_sweep_until > now;
    let active = t.enabled || t.state == TurretState::Recenter;
    let mark = list.fx_events.0.len();
    let t = turret(list, object, module, slot);
    if active {
        let status = if t.machine_sleep_till != 0 && now < t.machine_sleep_till {
            TurretStatus::Sleep(t.machine_sleep_till - now)
        } else {
            t.machine_sleep_till = 0;
            t.did_fire = false;
            let before = t.state;
            let mut status = turret_state_update(list, ctx, object, module, slot)?;
            if turret(list, object, module, slot).state != before {
                status = TurretStatus::Continue;
            }
            let status = turret_transitions(list, ctx, object, module, slot, status)?;
            let t = turret(list, object, module, slot);
            if t.did_fire {
                t.enable_sweep_until = now + 3;
            }
            status
        };
        turret_sound(list, object, slot, mark, hold);
        sleep = match status {
            TurretStatus::Sleep(frames) => frames,
            _ => UPDATE_SLEEP_NONE,
        };
    }
    turret(list, object, module, slot).sleep_until = now.wrapping_add(sleep);
    Ok(sleep)
}

/// `updateTurretAI`'s `startRotOrPitchSound` / `stopRotOrPitchSound`, for
/// the client: folds this run's turn markers (recorded since `mark`) into
/// one [`crate::fx_events::FxEvent::TurretSound`].
fn turret_sound(list: &mut ObjectList, object: usize, slot: usize, mark: usize, hold: bool) {
    use crate::fx_events::FxEvent;
    let id = list.objects[object].id;
    let events = &mut list.fx_events.0;
    let mark = mark.min(events.len());
    let turned = events[mark..].iter().any(
        |e| matches!(e, FxEvent::TurretTurned { object: o, slot: s } if *o == id && *s == slot),
    );
    let mut i = mark;
    while i < events.len() {
        if matches!(events[i], FxEvent::TurretTurned { .. }) {
            events.remove(i);
        } else {
            i += 1;
        }
    }
    list.fx_events.push(FxEvent::TurretSound {
        object: id,
        slot,
        turned,
        hold,
    });
}

/// A turret state's `StateReturnType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TurretStatus {
    Continue,
    Sleep(u32),
    Success,
    Failure,
}

/// `frameToSleepTime`: sleep until the sooner frame, or continue if it
/// has come.
fn frame_to_sleep_time(now: u32, a: u32, b: u32) -> TurretStatus {
    let frame = a.min(b);
    if frame > now {
        TurretStatus::Sleep(frame - now)
    } else {
        TurretStatus::Continue
    }
}

fn turret_data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
    slot: usize,
) -> &'a iron_dunes_data::module::TurretAiData {
    module_data(list, ctx, object, module)
        .and_then(ModuleData::ai_update)
        .and_then(|d| d.turrets[slot].as_ref())
        .expect("a turret's data")
}

/// The current turret state's `update`.
fn turret_state_update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> io::Result<TurretStatus> {
    let now = ctx.frame;
    let data = turret_data(list, ctx, object, module, slot);
    let building = list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0;
    let t = turret(list, object, module, slot);
    Ok(match t.state {
        // TurretAIIdleState: scans once its time comes, otherwise looks
        // for a mood target.
        TurretState::Idle => {
            if now >= t.next_idle_scan {
                return Ok(TurretStatus::Failure);
            }
            check_for_idle_mood_target(list, ctx, object, module, slot)?;
            let next_mood = ai(list, object, module).next_mood_check_time;
            frame_to_sleep_time(
                now,
                next_mood,
                turret(list, object, module, slot).next_idle_scan,
            )
        }
        // TurretAIIdleScanState and TurretAIRecenterTurretState: turn
        // at half speed to the scan angle, or back to the natural angle,
        // and the natural pitch; not while under construction.
        TurretState::IdleScan | TurretState::Recenter => {
            if building {
                return Ok(TurretStatus::Continue);
            }
            let mut angle = data.natural_turret_angle;
            if t.state == TurretState::IdleScan {
                angle += t.desired_angle;
            }
            let angle_aligned =
                turn_towards_angle(list, ctx, object, module, slot, data, angle, 0.5, 0.0)?;
            let pitch = data.natural_turret_pitch;
            let pitch_aligned = turn_towards_pitch(list, object, module, slot, data, pitch, 0.5)?;
            if angle_aligned && pitch_aligned {
                TurretStatus::Success
            } else {
                TurretStatus::Continue
            }
        }
        // TurretAIHoldTurretState: holds until its time, looking for a
        // mood target.
        TurretState::Hold => {
            if now >= t.hold_until {
                return Ok(TurretStatus::Success);
            }
            check_for_idle_mood_target(list, ctx, object, module, slot)?;
            let next_mood = ai(list, object, module).next_mood_check_time;
            frame_to_sleep_time(
                now,
                next_mood,
                turret(list, object, module, slot).hold_until,
            )
        }
        TurretState::Aim => turret_aim_update(list, ctx, object, module, slot)?,
        // The attack's fire state, with the turret's target and notified
        // of the shot.
        TurretState::Fire => {
            let (goal, position_target) = {
                let t = turret(list, object, module, slot);
                (t.target, t.target_is_position)
            };
            let step = if position_target {
                attack::fire_weapon_at_position(list, ctx, object, module, slot)?
            } else if goal != INVALID_ID {
                attack::fire_weapon(list, ctx, object, module, goal, Some(slot))?
            } else {
                // `m_att->isAttackingObject()` with a null goal object:
                // `AIAttackFireWeaponState::update` fails and re-aims, it
                // does not fire at the machine goal position.
                attack::Step::Failure
            };
            match step {
                attack::Step::Continue => TurretStatus::Continue,
                attack::Step::Success => TurretStatus::Success,
                attack::Step::Failure => TurretStatus::Failure,
            }
        }
    })
}

/// `State::friend_checkForTransitions` and `StateMachine::internalSetState`:
/// on success or failure the next state is entered (waking the machine),
/// and its `onEnter` result is checked in turn; a sleeping result puts
/// the machine to sleep. Continuing to fire, a victim out of range goes
/// back to aiming.
fn turret_transitions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
    mut status: TurretStatus,
) -> io::Result<TurretStatus> {
    let now = ctx.frame;
    loop {
        let t = turret(list, object, module, slot);
        let goal = t.target;
        let next = match (t.state, status) {
            (TurretState::Fire, TurretStatus::Continue) => {
                if !attack::out_of_weapon_range(list, ctx, object, module, goal)? {
                    return Ok(status);
                }
                TurretState::Aim
            }
            (_, TurretStatus::Continue) => return Ok(status),
            (_, TurretStatus::Sleep(frames)) => {
                t.machine_sleep_till = now.wrapping_add(frames);
                return Ok(status);
            }
            (TurretState::Idle, TurretStatus::Success) => TurretState::Idle,
            (TurretState::Idle, TurretStatus::Failure) => TurretState::IdleScan,
            (TurretState::IdleScan, _) => TurretState::Hold,
            (TurretState::Aim, TurretStatus::Success) => TurretState::Fire,
            (TurretState::Aim, TurretStatus::Failure) => TurretState::Hold,
            (TurretState::Fire, _) => TurretState::Aim,
            (TurretState::Hold, _) => TurretState::Recenter,
            (TurretState::Recenter, _) => TurretState::Idle,
        };
        turret_exit(list, ctx.frame, object, module, slot);
        let t = turret(list, object, module, slot);
        t.machine_sleep_till = 0;
        t.state = next;
        status = turret_enter(list, ctx, object, module, slot)?;
    }
}

/// The current turret state's `onEnter`.
fn turret_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> io::Result<TurretStatus> {
    let now = ctx.frame;
    let data = turret_data(list, ctx, object, module, slot);
    let state = turret(list, object, module, slot).state;
    Ok(match state {
        // The mood check is reset (the AI exists now; no turret is
        // synced), then the next idle scan drawn.
        TurretState::Idle => {
            ai_mut(list, object, module).reset_next_mood_check_time(now, ctx.force_idle_frames);
            let (min, max) = (data.min_idle_scan_interval, data.max_idle_scan_interval);
            let delay = ctx.random.inclusive_i32(min as i32, max as i32) as u32;
            let t = turret(list, object, module, slot);
            t.next_idle_scan = now.wrapping_add(delay);
            let next_idle_scan = t.next_idle_scan;
            let next_mood = ai(list, object, module).next_mood_check_time;
            frame_to_sleep_time(now, next_mood, next_idle_scan)
        }
        // An angle between the scan angles, either way; none to scan to
        // is done at once.
        TurretState::IdleScan => {
            let (min, max) = (data.min_idle_scan_angle, data.max_idle_scan_angle);
            if min == 0.0 && max == 0.0 {
                return Ok(TurretStatus::Success);
            }
            let mut desired = min + ctx.random.real_f32(0.0, max - min);
            if ctx.random.inclusive_i32(0, 1) == 0 {
                desired = -desired;
            }
            turret(list, object, module, slot).desired_angle = desired;
            TurretStatus::Continue
        }
        TurretState::Hold => turret_enter_hold(list, ctx, object, module, slot),
        TurretState::Aim | TurretState::Recenter => TurretStatus::Continue,
        // The turret machine's goal object is its target, none for a
        // position.
        TurretState::Fire => {
            let t = turret(list, object, module, slot);
            let goal = if t.has_target && !t.target_is_position {
                t.target
            } else {
                crate::object::INVALID_ID
            };
            match attack::enter_fire_weapon(list, ctx, object, module, goal)? {
                attack::Step::Continue => TurretStatus::Continue,
                attack::Step::Success => TurretStatus::Success,
                attack::Step::Failure => TurretStatus::Failure,
            }
        }
    })
}

/// `TurretAIHoldTurretState::onEnter`.
pub(super) fn turret_enter_hold(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> TurretStatus {
    let now = ctx.frame;
    let data = turret_data(list, ctx, object, module, slot);
    let t = turret(list, object, module, slot);
    t.hold_until = now.wrapping_add(data.recenter_time);
    let hold_until = t.hold_until;
    let next_mood = ai(list, object, module).next_mood_check_time;
    frame_to_sleep_time(now, next_mood, hold_until)
}

/// The current turret state's `onExit`, which only firing has.
pub(super) fn turret_exit(
    list: &mut ObjectList,
    now: u32,
    object: usize,
    module: usize,
    slot: usize,
) {
    if turret(list, object, module, slot).state == TurretState::Fire {
        attack::exit_fire_weapon(list, object, now);
    }
}

/// `AIUpdateInterface::isWeaponSlotOnTurretAndAimingAtTarget`
/// (`ea-AIUpdate.cpp:735-745`): the first turret carrying the slot answers
/// `TurretAI::isTryingToAimAtTarget` (`ea-TurretAI.cpp:498-505`): aiming,
/// with this victim as its object target. Asked while aiming,
/// `friend_getTurretTarget` forgets a dead or vanished target first.
pub(crate) fn is_weapon_slot_on_turret_and_aiming_at_target(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    weapon_slot: usize,
    victim: usize,
) -> bool {
    let turrets = ai(list, object, module).turrets.len();
    for slot in 0..turrets {
        if ai(list, object, module).turrets[slot].is_none() {
            continue;
        }
        if turret_data(list, ctx, object, module, slot).weapon_slots & (1 << weapon_slot) == 0 {
            continue;
        }
        let t = turret(list, object, module, slot);
        if t.state != TurretState::Aim || !t.has_target || t.target_is_position {
            return false;
        }
        let target = t.target;
        // `obj` keeps the goal even when it is dead and then cleared.
        let found = list.find(target);
        if found.is_none_or(|v| list.objects[v].effectively_dead) {
            let t = turret(list, object, module, slot);
            t.has_target = false;
            t.target = INVALID_ID;
            t.target_was_set_by_idle_mood = false;
        }
        return found == Some(victim);
    }
    false
}

/// `TurretAI::setTurretTargetObject` with `forceAttacking` FALSE.
pub(crate) fn set_turret_target(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
    victim: Option<usize>,
) {
    set_turret_target_forced(list, ctx, object, module, slot, victim, false);
}

/// `TurretAI::setTurretTargetObject`, on the object's turret if it has
/// it. A victim that is dead or not for this turret's weapon is none,
/// for a turret not linked to the others. A new victim sets aiming from
/// any other state; no victim holds an aiming turret. The state change
/// wakes the turret. `force` is the caller's `forceAttacking`: an attack
/// state passes whether its attack is forced, and the aim state then checks
/// the target with `ATTACK_CONTINUED_TARGET_FORCED`.
pub(crate) fn set_turret_target_forced(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
    victim: Option<usize>,
    force: bool,
) {
    if ai(list, object, module).turrets[slot].is_none() {
        return;
    }
    let linked = module_data(list, ctx, object, module)
        .and_then(ModuleData::ai_update)
        .is_some_and(|d| d.turrets_linked);
    let on_turret = attack::is_owners_weapon_on_turret(list, ctx, object, module, slot);
    let victim = victim.filter(|&v| linked || (!list.objects[v].effectively_dead && on_turret));
    let (id, team) = victim.map_or((INVALID_ID, None), |v| {
        (list.objects[v].id, Some(list.objects[v].team))
    });
    let t = turret(list, object, module, slot);
    t.has_target = victim.is_some();
    t.target_is_position = false;
    t.target = id;
    t.target_was_set_by_idle_mood = false;
    t.force_attacking = force;
    t.victim_team = team;
    let aiming = matches!(t.state, TurretState::Aim | TurretState::Fire);
    let next = match (victim.is_some(), aiming) {
        (true, false) => TurretState::Aim,
        (false, true) => TurretState::Hold,
        _ => return,
    };
    turret_exit(list, ctx.frame, object, module, slot);
    let status = if next == TurretState::Hold {
        turret(list, object, module, slot).state = next;
        turret_enter_hold(list, ctx, object, module, slot)
    } else {
        turret(list, object, module, slot).state = next;
        TurretStatus::Continue
    };
    let now = ctx.frame;
    let t = turret(list, object, module, slot);
    t.machine_sleep_till = match status {
        TurretStatus::Sleep(frames) => now.wrapping_add(frames),
        _ => 0,
    };
    t.sleep_until = now;
}

/// `TurretAIAimTurretState::update`: its victim dead or gone from reach
/// fails, and an idle mood's target is forgotten. The turret turns to it
/// (swinging around it while sweeping), and pitches; lined up and in
/// range, it fires. A bridge is aimed at its nearer attack point in 3D.
/// The enemy that decides the ground unit's pitch has already been cleared
/// by then in the original, so the adjustment is always made.
fn turret_aim_update(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> io::Result<TurretStatus> {
    let now = ctx.frame;
    let data = turret_data(list, ctx, object, module, slot);
    let t = turret(list, object, module, slot);
    if !t.has_target {
        return Ok(TurretStatus::Failure);
    }
    let position_target = t.target_is_position;
    if position_target {
        return turret_aim_position_update(list, ctx, object, module, slot);
    }
    let goal = t.target;
    let enemy = list
        .find(goal)
        .filter(|&v| !list.objects[v].effectively_dead);
    let Some(enemy) = enemy else {
        let t = turret(list, object, module, slot);
        t.has_target = false;
        t.target = INVALID_ID;
        t.target_was_set_by_idle_mood = false;
        return Ok(TurretStatus::Failure);
    };
    attack::update_weapon_set(list, ctx, object);
    let primary = attack::goal_object(list, object, module) == goal;
    // `turret->isForceAttacking() ? ATTACK_CONTINUED_TARGET_FORCED :
    // ATTACK_CONTINUED_TARGET`: the forced check takes the non-player
    // relationship branch, which the ported ability check selects by
    // command source.
    let source = ai(list, object, module).last_command_source;
    let forced = turret(list, object, module, slot).force_attacking;
    let check_source = if forced && source == CommandSource::Player {
        CommandSource::Script
    } else {
        source
    };
    let able = mood::is_able_to_attack(list, ctx, object)?
        && mood::is_able_to_attack_specific_object_forced(
            list,
            ctx,
            object,
            enemy,
            check_source,
            forced,
        )?;
    let weapons = mood::current_weapons(list, ctx, object);
    let mut in_range = false;
    for (i, weapon) in weapons.iter().enumerate() {
        if let Some(weapon) = weapon {
            if data.weapon_slots & (1 << i) != 0
                && mood::is_within_attack_range(list, ctx, object, enemy, weapon)?
            {
                in_range = true;
                break;
            }
        }
    }
    let team = list.objects[enemy].team;
    let t = turret(list, object, module, slot);
    if !able || (!primary && !in_range) || t.victim_team != Some(team) {
        if t.target_was_set_by_idle_mood {
            set_turret_target(list, ctx, object, module, slot, None);
        }
        return Ok(TurretStatus::Failure);
    }
    let current = list.objects[object].weapon_set.current;
    let Some(weapon) = weapons[current] else {
        return Ok(TurretStatus::Failure);
    };
    let position = if is_kind_of(
        &ctx.things.templates[list.objects[enemy].template],
        "BRIDGE",
    ) {
        let points = crate::terrain::get_bridge_attack_points(
            &list.bridges,
            list.objects[enemy].id,
            list.objects[enemy].position,
        );
        let dist_sqr1 =
            crate::partition::boundary_distance_3d_from(list, points[0], object, f32::MAX).1;
        let dist_sqr2 =
            crate::partition::boundary_distance_3d_from(list, points[1], object, f32::MAX).1;
        if dist_sqr2 < dist_sqr1 {
            points[1]
        } else {
            points[0]
        }
    } else {
        list.objects[enemy].position
    };
    let rel = relative_angle_2d(&list.objects[object], position);
    let sweep = data.fire_angle_sweep[current];
    let t = turret(list, object, module, slot);
    let mut aim = rel;
    let mut modifier = 1.0;
    if sweep > 0.0 && t.enable_sweep_until != 0 && t.enable_sweep_until > now {
        aim += if t.positive_sweep { sweep } else { -sweep };
        modifier = data.sweep_speed_modifier[current];
    }
    const REL_THRESH: f32 = 0.035;
    let mut aligned = turn_towards_angle(
        list, ctx, object, module, slot, data, aim, modifier, REL_THRESH,
    )?;
    if sweep > 0.0 {
        let t = turret(list, object, module, slot);
        if aligned {
            t.positive_sweep = !t.positive_sweep;
        }
        aligned = normalize_angle(rel - t.angle)?.abs() < sweep;
    }
    let mut pitch_aligned = true;
    if data.allows_pitch {
        let desired = if data.fire_pitch > 0.0 {
            data.fire_pitch
        } else {
            let o = &list.objects[object];
            let z = position[2] - o.position[2] - max_height_above_position(o) / 2.0;
            let (x, y) = (position[0] - o.position[0], position[1] - o.position[1]);
            let length = (x * x + y * y + z * z).sqrt();
            // The `asin` argument's `v.length()` adds y² and z² before x²
            // (0x77ff7a-0x77ff91); the test and the ground pitch's add
            // x² and y² first.
            let actual = if length > 0.0 {
                iron_dunes_core::fast_math::x87_asin(z / ((y * y + z * z) + x * x).sqrt())
            } else {
                0.0
            };
            let mut desired = actual.max(data.min_pitch);
            if data.ground_unit_pitch > 0.0 {
                let bonus = compute_bonus(list, ctx, object, weapon)?;
                let range = mood::attack_range(weapon, &bonus).max(1.0);
                let ground = data.ground_unit_pitch * (length / range);
                desired = (actual + ground).max(data.min_pitch);
            }
            desired
        };
        pitch_aligned = turn_towards_pitch(list, object, module, slot, data, desired, 1.0)?;
    }
    if aligned
        && pitch_aligned
        && mood::is_within_attack_range(list, ctx, object, enemy, weapon)?
        && in_range
    {
        return Ok(TurretStatus::Success);
    }
    Ok(TurretStatus::Continue)
}

/// `TurretAIAimTurretState::update`'s `TARGET_POSITION` branch: no victim
/// checks, the machine's goal position, and the current weapon's sweep and
/// pitch. Lined up, pitched and with the position in range, it fires.
fn turret_aim_position_update(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> io::Result<TurretStatus> {
    let now = ctx.frame;
    let data = turret_data(list, ctx, object, module, slot);
    attack::update_weapon_set(list, ctx, object);
    let position = attack::goal_position(list, object, module);
    let current = list.objects[object].weapon_set.current;
    let weapons = mood::current_weapons(list, ctx, object);
    let Some(weapon) = weapons[current] else {
        return Ok(TurretStatus::Failure);
    };
    let rel = relative_angle_2d(&list.objects[object], position);
    let sweep = data.fire_angle_sweep[current];
    let t = turret(list, object, module, slot);
    let mut aim = rel;
    let mut modifier = 1.0;
    if sweep > 0.0 && t.enable_sweep_until != 0 && t.enable_sweep_until > now {
        aim += if t.positive_sweep { sweep } else { -sweep };
        modifier = data.sweep_speed_modifier[current];
    }
    const REL_THRESH: f32 = 0.035;
    let mut aligned = turn_towards_angle(
        list, ctx, object, module, slot, data, aim, modifier, REL_THRESH,
    )?;
    if sweep > 0.0 {
        let t = turret(list, object, module, slot);
        if aligned {
            t.positive_sweep = !t.positive_sweep;
        }
        aligned = normalize_angle(rel - t.angle)?.abs() < sweep;
    }
    let mut pitch_aligned = true;
    if data.allows_pitch {
        let desired = if data.fire_pitch > 0.0 {
            data.fire_pitch
        } else {
            let o = &list.objects[object];
            let z = position[2] - o.position[2] - max_height_above_position(o) / 2.0;
            let (x, y) = (position[0] - o.position[0], position[1] - o.position[1]);
            let length = (x * x + y * y + z * z).sqrt();
            // The `asin` argument's `v.length()` adds y² and z² before x²
            // (0x77ff7a-0x77ff91); the test and the ground pitch's add
            // x² and y² first.
            let actual = if length > 0.0 {
                iron_dunes_core::fast_math::x87_asin(z / ((y * y + z * z) + x * x).sqrt())
            } else {
                0.0
            };
            let mut desired = actual.max(data.min_pitch);
            if data.ground_unit_pitch > 0.0 {
                let bonus = compute_bonus(list, ctx, object, weapon)?;
                let range = mood::attack_range(weapon, &bonus).max(1.0);
                let ground = data.ground_unit_pitch * (length / range);
                desired = (actual + ground).max(data.min_pitch);
            }
            desired
        };
        pitch_aligned = turn_towards_pitch(list, object, module, slot, data, desired, 1.0)?;
    }
    if aligned
        && pitch_aligned
        && attack::is_within_attack_range_at(list, ctx, object, position, weapon)?
    {
        return Ok(TurretStatus::Success);
    }
    Ok(TurretStatus::Continue)
}

/// `GeometryInfo::getMaxHeightAbovePosition`.
pub(crate) fn max_height_above_position(o: &crate::object::Object) -> f32 {
    match GEOMETRY_NAMES[o.geometry.geometry_type] {
        "SPHERE" => o.geometry.major_radius,
        _ => o.geometry.height,
    }
}

/// `TurretAI::friend_turnTowardsAngle`: within a turn of it the turret
/// snaps there and clears its object's `TURRET_ROTATE`, otherwise it
/// turns toward it and sets `TURRET_ROTATE` (`reference/ea-TurretAI.cpp`
/// 392-417). The condition is kept because a container's
/// `OpenContain::update` redeploys its riders when it changes
/// (`monitorConditionChanges`), after the container has moved this frame.
/// A turned turret makes its object's container redeploy its occupants
/// at once as well (`reactToTurretChange`).
#[allow(clippy::too_many_arguments)]
fn turn_towards_angle(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
    data: &iron_dunes_data::module::TurretAiData,
    desired: f32,
    rate_modifier: f32,
    rel_thresh: f32,
) -> io::Result<bool> {
    let desired = normalize_angle(desired)?;
    let t = turret(list, object, module, slot);
    let original = t.angle;
    let rate = data.turn_rate * rate_modifier;
    let diff = normalize_angle(desired - original)?;
    let mut actual = original;
    let rotating = crate::art::condition_bit("TURRET_ROTATE");
    let snapped = diff.abs() < rate;
    if snapped {
        actual = desired;
    } else if diff > 0.0 {
        actual += rate;
    } else {
        actual -= rate;
    }
    let angle = normalize_angle(actual)?;
    let conditions = &mut list.objects[object].module_conditions;
    if snapped {
        *conditions &= !rotating;
    } else {
        *conditions |= rotating;
        // `m_playRotSound = true`.
        let id = list.objects[object].id;
        list.fx_events
            .push(crate::fx_events::FxEvent::TurretTurned { object: id, slot });
    }
    turret(list, object, module, slot).angle = angle;
    if angle != original {
        crate::contain::redeploy_occupants(list, ctx, object)?;
    }
    Ok((angle - desired).abs() <= rel_thresh)
}

/// `TurretAI::friend_turnTowardsPitch`, for a turret that pitches.
fn turn_towards_pitch(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    slot: usize,
    data: &iron_dunes_data::module::TurretAiData,
    desired: f32,
    rate_modifier: f32,
) -> io::Result<bool> {
    if !data.allows_pitch {
        return Ok(true);
    }
    let desired = normalize_angle(desired)?;
    let t = turret(list, object, module, slot);
    let rate = data.pitch_rate * rate_modifier;
    let diff = normalize_angle(desired - t.pitch)?;
    let mut actual = t.pitch;
    let turned = diff.abs() >= rate;
    if !turned {
        actual = desired;
    } else if diff > 0.0 {
        actual += rate;
    } else {
        actual -= rate;
    }
    t.pitch = normalize_angle(actual)?;
    let pitch = t.pitch;
    if turned {
        // `m_playPitchSound = true`.
        let id = list.objects[object].id;
        list.fx_events
            .push(crate::fx_events::FxEvent::TurretTurned { object: id, slot });
    }
    Ok(pitch == desired)
}

/// `TurretAI::friend_checkForIdleMoodTarget`: the AI's mood target becomes
/// the turret's own, an attack of opportunity, unless its mood ignores
/// everything while idle.
fn check_for_idle_mood_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> io::Result<()> {
    if mood_action_adjustment_ignores_all(list, ctx, object, module) {
        return Ok(());
    }
    if let Some(enemy) = mood::next_mood_target(list, ctx, object, module, true, true)? {
        attack::update_weapon_set(list, ctx, object);
        set_turret_target(list, ctx, object, module, slot, Some(enemy));
        attack::choose_best_weapon(list, ctx, object, enemy, CommandSource::Ai)?;
        turret(list, object, module, slot).target_was_set_by_idle_mood = true;
    }
    Ok(())
}

/// Which `AIAttackMoveStateMachine` the current state owns and has in its
/// idle state: `AI_ATTACK_MOVE_TO`'s machine, or the one of an attack-
/// follow waypoint path. `None` for any other state or while its
/// sub-machine is attacking.
pub(super) fn attack_idle_machine(
    list: &ObjectList,
    object: usize,
    module: usize,
) -> Option<AttackIdleMachine> {
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        return None;
    };
    let machine = ai.machine.as_ref()?;
    match machine.state {
        AiStateId::AttackMoveTo(_) => Some(AttackIdleMachine::AttackMove),
        AiStateId::FollowWaypointPath(ref follow) if follow.attack_follow => {
            Some(if follow.as_group {
                AttackIdleMachine::FollowTeam
            } else {
                AttackIdleMachine::FollowIndividuals
            })
        }
        _ => None,
    }
}

/// An attack sub-machine's `AIIdleState::onEnter`: reset the object's mood
/// check and draw the sub-machine's `m_initialSleepOffset`.
pub(super) fn enter_attack_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    which: AttackIdleMachine,
) -> u16 {
    let (now, force_idle_frames) = (ctx.frame, ctx.force_idle_frames);
    ai_mut(list, object, module).enter_attack_idle(ctx.random, now, force_idle_frames, which)
}

/// `AIUpdateInterface::aiAttackMoveToPosition` from a command: the command
/// enters `AI_ATTACK_MOVE_TO`, whose `onEnter` puts its sub-machine in
/// idle (resetting the mood check and drawing) whenever it takes effect.
/// A command the unit ignores leaves the machine alone and draws nothing.
pub(crate) fn ai_attack_move_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    moving::ai_attack_move_to_position(list, ctx, object, module, pos, source)
}

/// A main state leaving an attack state whose move already entered the
/// main idle state: the original ran the sub-machine's idle `onEnter`
/// first and the main idle's second, so exchange the two offsets. The
/// attack states' `onExit` sets the sub-machine to `AI_IDLE` even when an
/// attack that ended earlier in the same update already put it there, and
/// `StateMachine::internalSetState` exits and re-enters the idle state, so
/// that draw also comes before the main idle's
/// (`reference/ea-AIStates.cpp:3589-3593`, `:4499-4503`,
/// `reference/ea-StateMachine.cpp:563`).
pub(super) fn leave_attack_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    which: AttackIdleMachine,
) {
    enter_attack_idle(list, ctx, object, module, which);
    let main_idle = matches!(
        ai(list, object, module).machine.as_ref().map(|m| &m.state),
        Some(AiStateId::Idle)
    );
    if main_idle {
        ai_mut(list, object, module).swap_attack_idle_offset_with_main(which);
    }
}

/// `AIStateMachine::updateStateMachine`: a temporary state updates in
/// place of the current state until it ends
/// ([`moving::update_temporary_state`]). Then
/// `StateMachine::updateStateMachine`: asleep, it sleeps on (the idle,
/// move-to and follow-path states have no transitions to check); awake, the state
/// updates, and the idle state may sleep. Returns the frames to sleep,
/// `None` to run next frame.
fn update_state_machine(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<u32>> {
    let now = ctx.frame;
    let Some(machine) = &mut ai_mut(list, object, module).machine else {
        return Err(unsupported("an AI without its state machine"));
    };
    if machine.temporary.is_some() {
        let continue_state = moving::update_temporary_state(list, ctx, object, module)?;
        if !continue_state {
            return Ok(None);
        }
    }
    // `StateMachine::updateStateMachine` with no current state fails,
    // sleeping or not (`ea-StateMachine.cpp:422-474`), so the AI keeps
    // updating every frame.
    if let Some(machine) = &mut ai_mut(list, object, module).machine {
        if machine.state == AiStateId::Stateless {
            if machine.sleep_till == 0 || now >= machine.sleep_till {
                machine.sleep_till = 0;
            }
            return Ok(None);
        }
    }
    let attack_idle_before = attack_idle_machine(list, object, module);
    let machine = ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine");
    if machine.sleep_till != 0 && now < machine.sleep_till {
        return Ok(Some(machine.sleep_till - now));
    }
    machine.sleep_till = 0;
    match machine.state {
        AiStateId::MoveTo(_) => {
            moving::update_move_to(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Attack(_) => {
            attack::update_attack(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::ReturningForLanding(_)
        | AiStateId::ReturnToDeadAirfield(_)
        | AiStateId::CirclingDeadAirfield { .. }
        | AiStateId::AwaitingRunway { .. }
        | AiStateId::JetFlight(_)
        | AiStateId::HeliFlight(_)
        | AiStateId::Taxi(_)
        | AiStateId::PauseBeforeTakeoff(_)
        | AiStateId::ParkOrient
        | AiStateId::ReloadAmmo { .. } => {
            jet::update_state(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::FollowPath(_) => {
            moving::update_follow_path(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::FollowWaypointPath(_) => {
            let before = attack_idle_before;
            let entered_idle = moving::update_follow_waypoint_path(list, ctx, object, module)?;
            let after = attack_idle_machine(list, object, module);
            match (before, after) {
                // A mood turns the waypoint path into an attack-follow one:
                // `AIAttackFollowWaypointPathState::onEnter` enters its
                // sub-machine's idle, which resets the mood check and draws
                // (inside the update when it went on past the change).
                (None, Some(which)) => {
                    if !entered_idle {
                        enter_attack_idle(list, ctx, object, module, which);
                    }
                }
                // The path ends, or another state replaces it. Its
                // sub-machine's `onExit` enters its idle; when the main
                // idle was entered too, the sub-machine's draw came first.
                (Some(which), None) => {
                    leave_attack_idle(list, ctx, object, module, which);
                }
                _ => {}
            }
            return Ok(None);
        }
        AiStateId::AttackMoveTo(_) => {
            let before = attack_idle_before;
            moving::update_attack_move_to(list, ctx, object, module)?;
            moving::remember_attack_move(list, object, module);
            if before == Some(AttackIdleMachine::AttackMove)
                && attack_idle_machine(list, object, module).is_none()
            {
                // `AIAttackMoveToState::onExit`: its sub-machine goes to
                // its idle, resetting the mood check and drawing, before
                // the main state's next `onEnter`.
                leave_attack_idle(list, ctx, object, module, AttackIdleMachine::AttackMove);
            }
            return Ok(None);
        }
        AiStateId::Hunt(_) => {
            hunt::update(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Guard(_) => {
            let frames = guard::update(list, ctx, object, module)?;
            if let Some(frames) = frames {
                ai_mut(list, object, module)
                    .machine
                    .as_mut()
                    .expect("a machine")
                    .sleep_till = now + frames;
            }
            return Ok(frames);
        }
        AiStateId::ChinookFlight { .. } => {
            chinook::update_flight(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::MoveAndEvacuate(_) => {
            evacuate::update_move_and_evacuate(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::MoveAndDelete(_) => {
            evacuate::update_move_and_delete(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Wander(_) => {
            wander::update_wander(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::WanderInPlace(_) => {
            wander::update_wander_in_place(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::MoveAwayFromRepulsors(_) => {
            wander::update_move_away_from_repulsors(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::MoveAndTighten(_) => {
            moving::update_move_and_tighten(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::FollowWaypointExact(_) => {
            wander::update_follow_exact(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Enter(_) => {
            moving::update_enter(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Dock(_) => {
            docking::update_dock(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Exit { .. } => {
            deliver::update_exit(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Dead => {
            dead_update(list, ctx, object, module);
            return Ok(None);
        }
        AiStateId::Busy => return Ok(None),
        AiStateId::ChinookMoveToBuilding(_) => {
            combat_drop::update_move_to_building(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::ChinookCombatDrop(_) => {
            combat_drop::update_combat_drop(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Rappel(_) => {
            combat_drop::update_rappel(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Face { .. } => {
            face::update(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::HackInternetUnpacking { .. }
        | AiStateId::HackInternet { .. }
        | AiStateId::HackInternetPacking { .. } => {
            hack::update_state(list, ctx, object, module)?;
            return Ok(None);
        }
        AiStateId::Idle => {}
        AiStateId::Stateless => unreachable!("a stateless machine fails before its state"),
    }
    let frames = idle_update(list, ctx, object, module)?;
    let machine = ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine");
    machine.sleep_till = now + frames;
    Ok(Some(frames))
}

/// `AIIdleState::update`: once, the idle state's first update puts a
/// unit moving on the ground at its goal (on the first frames, moving it
/// there); then it looks for something to do and sleeps two seconds and
/// its random offset, or until its next mood check if sooner (keeping
/// the offset for next time).
fn idle_update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    do_init_idle_state(list, ctx, object, module)?;
    let now = ctx.frame;
    let machine = ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine");
    let mut time_to_sleep =
        IDLE_COUNTDOWN_DELAY as u32 + u32::from(machine.idle_initial_sleep_offset);
    let old_offset = machine.idle_initial_sleep_offset;
    machine.idle_initial_sleep_offset = 0;

    // The machine is never locked as a game starts.
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    if is_kind_of(thing, "CAN_BE_REPULSED") {
        let range = o.vision_range;
        if closest_repulsor(list, ctx, object, range)?.is_some() {
            wander::enter_move_away_from_repulsors(list, ctx, object, module)?;
            return Ok(0);
        }
    }
    check_for_crate_to_pickup(list, object, module);
    let o = &list.objects[object];
    if o.disabled_mask & DISABLED_STOPS_TARGETING == 0
        && !mood_action_adjustment_ignores_all(list, ctx, object, module)
    {
        if let Some(enemy) = mood::next_mood_target(list, ctx, object, module, true, true)? {
            attack::ai_attack_object(list, ctx, object, module, enemy)?;
            return Ok(0);
        }
    }
    let ai = ai_mut(list, object, module);
    if ai.next_mood_check_time > now {
        let mood_sleep = ai.next_mood_check_time - now;
        if mood_sleep < time_to_sleep {
            time_to_sleep = mood_sleep;
            ai.machine
                .as_mut()
                .expect("a machine")
                .idle_initial_sleep_offset = old_offset;
        }
    }
    Ok(time_to_sleep)
}

/// `AIIdleState::doInitIdleState`, once: an idle unit moving on the
/// ground, anywhere but the origin, claims the cells around it and,
/// unless its locomotor is ultra-accurate, is put at its goal on frames
/// 0 and 1 (later it would slide there, which is compiled out) and
/// claims them again. Its locomotor goal and victim are none, as they
/// already are.
fn do_init_idle_state(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let machine = ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine");
    if !machine.idle_inited {
        return Ok(());
    }
    machine.idle_inited = false;
    let state = ai(list, object, module);
    let ultra_accurate = state
        .current_locomotor
        .is_some_and(|i| state.locomotor_set.locomotors[i].flags & ULTRA_ACCURATE != 0);
    if is_idle_now(list, object, module) && is_doing_ground_movement(list, ctx, object, state)? {
        let pos = list.objects[object].position;
        if pos != [0.0; 3] {
            let layer = list.objects[object].layer;
            update_goal(list, ctx, object, pos, layer)?;
            if !ultra_accurate {
                if let Some(goal) = goal_position(list, ctx, object) {
                    if ctx.frame <= 1 {
                        set_position(list, ctx, object, goal)?;
                    }
                    update_goal(list, ctx, object, goal, layer)?;
                }
            }
        }
    }
    // `AIIdleState::doInitIdleState` always ends by clearing the locomotor
    // goal and current victim (`reference/ea-AIStates.cpp:1385-1386`),
    // whatever the ground-movement branch did.
    jet::set_locomotor_goal_none(list, object, module);
    ai_mut(list, object, module).current_victim = INVALID_ID;
    Ok(())
}

/// `getMoodMatrixActionAdjustment(MM_Action_Idle)` includes
/// `MAA_Affect_Range_IgnoreAll`: only for a computer player's unit
/// asleep, and never for a mob member (infantry ignored in the GUI).
fn mood_action_adjustment_ignores_all(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_kind_of(thing, "INFANTRY") && is_kind_of(thing, "IGNORED_IN_GUI") {
        return false;
    }
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].player_type != PlayerType::Human
        && ai(list, object, module).attitude == AI_SLEEP
}

/// `chooseGoodLocomotorFromCurrentSet`, with the current locomotor
/// before it: the first for the surfaces of the cell under the object,
/// else the one it had (for one that slid onto a cell it cannot move
/// on), else the first for the ground. A locomotor newly current loses
/// its precise height, no-slowdown and ultra-accurate flags.
fn choose_good_locomotor(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let [x, y, _] = list.objects[object].position;
    let Some(surfaces) = list
        .pathfinder
        .valid_surfaces_at(list.objects[object].layer, x, y)
    else {
        return Err(unsupported(
            "the current locomotor, which the pathfinder's cells pick, is not known",
        ));
    };
    let store: &LocomotorStore = ctx.locomotors;
    let ai = ai_mut(list, object, module);
    let find = |ai: &AiState, mask: u32| {
        ai.locomotor_set
            .locomotors
            .iter()
            .position(|l| store.templates.get(&l.template).map_or(0, |t| t.surfaces) & mask != 0)
    };
    let previous = ai.current_locomotor;
    let chosen = find(ai, surfaces)
        .or(previous)
        .or_else(|| find(ai, surface("GROUND")));
    ai.current_locomotor = chosen;
    ai.current_locomotor_known = true;
    if chosen != previous {
        if let Some(i) = chosen {
            ai.locomotor_set.locomotors[i].flags &=
                !(PRECISE_Z_POS | NO_SLOW_DOWN_AS_APPROACHING_DEST | ULTRA_ACCURATE);
            list.recompute_group_speed_of(object);
        }
    }
    Ok(())
}

/// `AIUpdateInterface::doLocomotor`: an immobile object sleeps; the
/// current locomotor is chosen again where the object is and sets
/// physics' options. A goal on a path is followed
/// ([`moving::locomotor_on_path`]); with no goal and no final position
/// to reach, as for an idle unit, the locomotor holds the object's
/// position; then the object is an airborne target if above the
/// locomotor's targeting height. It sleeps forever once nothing needs
/// calling every frame.
fn do_locomotor(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "IMMOBILE",
    ) {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    choose_good_locomotor(list, ctx, object, module)?;
    let state = ai_mut(list, object, module);
    state.blocked_frames = if state.is_blocked {
        state.blocked_frames + 1
    } else {
        0
    };
    state.is_blocked = false;
    let Some(current) = state.current_locomotor else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    let loco = template(ctx, &state.locomotor_set.locomotors[current]);
    let ultra = state.locomotor_set.locomotors[current].flags & ULTRA_ACCURATE != 0;
    if let Some(p) = physics_module(list, ctx, object) {
        let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state else {
            unreachable!("a physics module");
        };
        physics.extra_friction = loco.extra_2d_friction + if ultra { EXTRA_FRIC } else { 0.0 };
        for (flag, on) in [
            (
                APPLY_FRICTION2D_WHEN_AIRBORNE,
                loco.apply_2d_friction_when_airborne,
            ),
            (STICK_TO_GROUND, loco.stick_to_ground),
        ] {
            if on {
                physics.flags |= flag;
            } else {
                physics.flags &= !flag;
            }
        }
    }
    let blocked = ai(list, object, module).blocked_frames > 0;
    // Now it's over, it's dead, and it hasn't done anything that it wants.
    let dead = ai(list, object, module).is_ai_dead && !loco.locomotor_works_when_dead;
    if !dead {
        match ai(list, object, module).locomotor_goal {
            LocomotorGoalType::PositionOnPath => {
                return moving::locomotor_on_path(list, ctx, object, module, current, blocked);
            }
            LocomotorGoalType::PositionExplicit(goal) => {
                return moving::locomotor_explicit(
                    list, ctx, object, module, current, goal, blocked,
                );
            }
            LocomotorGoalType::Angle(angle) => {
                return moving::locomotor_angle(list, ctx, object, module, current, angle, blocked);
            }
            LocomotorGoalType::None => {}
        }
    }
    let requires_constant_calling =
        dead || maintain_current_position(list, ctx, object, module, current)?;
    // `getHeightAboveTerrain()`, which caches (reference/ea-AIUpdate.cpp:
    // 2299-2303; see `moving::finish_locomotor`).
    let height = height_above_terrain(list, ctx, object)?;
    let o = &mut list.objects[object];
    if height > loco.airborne_targeting_height as f32 {
        o.status |= OBJECT_STATUS_AIRBORNE_TARGET;
    } else {
        o.status &= !OBJECT_STATUS_AIRBORNE_TARGET;
    }
    ai_mut(list, object, module).cur_max_blocked_speed = FAST_AS_POSSIBLE;
    Ok(if requires_constant_calling {
        UPDATE_SLEEP_NONE
    } else {
        UPDATE_SLEEP_FOREVER
    })
}

/// `Locomotor::locoUpdate_maintainCurrentPosition`: the position to hold
/// is where the object first held; the donut timer restarts and the
/// locomotor stops braking. Legs, climbers, wheels, motorcycles, treads
/// and any other appearance only stop turning and stop a moving object;
/// legs, climbers, wheels, motorcycles and treads then need no calling.
/// Thrust moves toward the point at its least speed; hover brakes a
/// motive object (moving across the ground), and wings circle a motive
/// object above the terrain. Then the height behavior lifts the object
/// toward its preferred height (over the surface or absolute), as a
/// motive force.
fn maintain_current_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
) -> io::Result<bool> {
    let pos = list.objects[object].position;
    let now = ctx.frame;
    let has_physics = physics_module(list, ctx, object);
    let state = ai_mut(list, object, module);
    let locomotor = &mut state.locomotor_set.locomotors[current];
    if locomotor.flags & MAINTAIN_POS_IS_VALID == 0 {
        locomotor.maintain_pos = pos;
        locomotor.flags |= MAINTAIN_POS_IS_VALID;
    }
    locomotor.donut_timer = now + DONUT_TIME_DELAY_FRAMES;
    locomotor.flags &= !IS_BRAKING;
    let locomotor = locomotor.clone();
    let Some(p) = has_physics else {
        return Ok(true);
    };
    let loco = template(ctx, &locomotor);
    let ModuleState::Physics(physics) = &list.objects[object].modules[p].state else {
        unreachable!("a physics module");
    };
    let motive = physics.motive_force_expires > now;
    let moving_2d = physics.vel[0] != 0.0 || physics.vel[1] != 0.0;
    // Each sets physics' turning to none.
    let appearance = APPEARANCE_NAMES[loco.appearance];
    let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state else {
        unreachable!("a physics module");
    };
    physics.turning = 0;
    // maintainCurrentPositionOther, which legs, wheels and treads also
    // use, and EA's default case: a motive object has its velocity
    // scrubbed. Thrust, hover and wings have their own maintenance.
    if !matches!(appearance, "THRUST" | "HOVER" | "WINGS") && motive {
        locomotion::scrub_velocity_2d(physics, 0.0);
    }
    let mut requires_constant_calling = match appearance {
        "TWO_LEGS" | "CLIMBER" | "FOUR_WHEELS" | "MOTORCYCLE" | "TREADS" => false,
        "THRUST" => {
            locomotion::maintain_current_position_thrust(list, ctx, object, module, current, p)?;
            true
        }
        "OTHER" => true,
        // maintainCurrentPositionHover: a motive object brakes toward its
        // least speed, unless its forward speed is already within it (as
        // with no speed across the ground).
        "HOVER" => {
            if motive && moving_2d {
                locomotion::stop_hovering(list, ctx, object, module, current, p)?;
            }
            true
        }
        // maintainCurrentPositionWings: a motive object above the terrain
        // circles its position.
        "WINGS" => {
            let ground = clipped_layer_height(
                &list.bridges,
                &list.pathfinder,
                ctx,
                pos[0],
                pos[1],
                list.objects[object].layer,
            )?;
            if motive && pos[2] - ground > 0.0 {
                locomotion::circle_over_position(list, ctx, object, module, current, p)?;
            }
            true
        }
        // maintainCurrentPositionOther is also EA's default case.
        _ => true,
    };
    if handle_behavior_z(
        list,
        ctx,
        object,
        module,
        current,
        p,
        locomotor.maintain_pos,
    )? {
        requires_constant_calling = true;
    }
    Ok(requires_constant_calling)
}

/// `Locomotor::handleBehaviorZ`: whether the locomotor needs calling
/// every frame for its height, and either a direct placement at sea level
/// or a fixed height over the surface, the absolute, or the ground and
/// the structures on it, or, toward a preferred height over the surface,
/// absolute or highest layer (or the goal's, precisely), a lift as a
/// motive force.
pub(crate) fn handle_behavior_z(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    p: usize,
    goal: [f32; 3],
) -> io::Result<bool> {
    let pos = list.objects[object].position;
    let locomotor = ai(list, object, module).locomotor_set.locomotors[current].clone();
    let loco = template(ctx, &locomotor);
    let ModuleState::Physics(physics) = &list.objects[object].modules[p].state else {
        unreachable!("a physics module");
    };
    let vel_z = physics.vel[2];
    let mass = crate::physics::get_mass(list, ctx, object);
    let mut requires_constant_calling = false;
    let precise = locomotor.flags & PRECISE_Z_POS != 0;
    match BEHAVIOR_Z_NAMES[loco.behavior_z] {
        "NO_Z_MOTIVE_FORCE" => {}
        "SEA_LEVEL" => {
            requires_constant_calling = true;
            if list.objects[object].disabled_mask & (1 << DISABLED_HELD) == 0 {
                let pos = list.objects[object].position;
                let z = match ctx.terrain {
                    Some(terrain) if terrain.is_underwater(pos[0], pos[1])? => terrain
                        .water_height(pos[0], pos[1])?
                        .expect("water height at an underwater point"),
                    // `getLayerHeight` clips by default: off a wall or a
                    // bridge of the object's layer is the ground.
                    _ => clipped_layer_height(
                        &list.bridges,
                        &list.pathfinder,
                        ctx,
                        pos[0],
                        pos[1],
                        list.objects[object].layer,
                    )?,
                };
                set_position(list, ctx, object, [pos[0], pos[1], z])?;
            }
        }
        name @ ("FIXED_SURFACE_RELATIVE_HEIGHT" | "FIXED_ABSOLUTE_HEIGHT") => {
            requires_constant_calling = true;
            let pos = list.objects[object].position;
            let surface = if name == "FIXED_SURFACE_RELATIVE_HEIGHT" {
                match ctx.terrain {
                    Some(terrain) => terrain.surface_height(pos[0], pos[1])?,
                    None => 0.0,
                }
            } else {
                0.0
            };
            set_position(
                list,
                ctx,
                object,
                [pos[0], pos[1], locomotor.preferred_height + surface],
            )?;
        }
        "FIXED_RELATIVE_TO_GROUND_AND_BUILDINGS" => {
            requires_constant_calling = true;
            let pos = list.objects[object].position;
            let surface = ground_or_structure_height(list, ctx, pos[0], pos[1])?;
            set_position(
                list,
                ctx,
                object,
                [pos[0], pos[1], locomotor.preferred_height + surface],
            )?;
        }
        name @ ("SURFACE_RELATIVE_HEIGHT" | "ABSOLUTE_HEIGHT") => {
            requires_constant_calling = true;
            if locomotor.preferred_height != 0.0 || precise {
                let surface_rel = name == "SURFACE_RELATIVE_HEIGHT";
                let surface = match (surface_rel, ctx.terrain) {
                    (true, Some(terrain)) => terrain.surface_height(pos[0], pos[1])?,
                    _ => 0.0,
                };
                let mut preferred = locomotor.preferred_height + surface;
                if precise {
                    preferred = goal[2];
                }
                let delta = (preferred - pos[2]) * locomotor.preferred_height_damping;
                let preferred = pos[2] + delta;
                let damage = list.objects[object]
                    .body
                    .and_then(|b| match &list.objects[object].modules[b].state {
                        ModuleState::ActiveBody(body) => Some(body.damage_state),
                        _ => None,
                    })
                    .unwrap_or(0);
                let lift = calc_lift_to_use(ctx, &locomotor, damage, vel_z, pos[2], preferred);
                if lift != 0.0 {
                    let force = lift * mass;
                    apply_motive_force(list, ctx, object, p, [0.0, 0.0, force]);
                }
            }
        }
        "RELATIVE_TO_HIGHEST_LAYER" => {
            requires_constant_calling = true;
            if locomotor.preferred_height != 0.0 || precise {
                // Off the ground, never the ground layer.
                let mut layer = list.objects[object].layer;
                if layer == LAYER_GROUND {
                    layer = highest_layer_for_destination(list, ctx, pos)?;
                }
                // "Return the height, even if off the edge of the bridge
                // proper" (`Locomotor.cpp`, `clip = false`).
                let surface = unclipped_layer_height(list, ctx, pos[0], pos[1], layer)?;
                let mut preferred = locomotor.preferred_height + surface;
                if precise {
                    preferred = goal[2];
                }
                let delta = (preferred - pos[2]) * locomotor.preferred_height_damping;
                let preferred = pos[2] + delta;
                let damage = list.objects[object]
                    .body
                    .and_then(|b| match &list.objects[object].modules[b].state {
                        ModuleState::ActiveBody(body) => Some(body.damage_state),
                        _ => None,
                    })
                    .unwrap_or(0);
                let lift = calc_lift_to_use(ctx, &locomotor, damage, vel_z, pos[2], preferred);
                if lift != 0.0 {
                    let force = lift * mass;
                    apply_motive_force(list, ctx, object, p, [0.0, 0.0, force]);
                }
            }
        }
        // EA's switch has no default case: any other value only needs
        // calling every frame.
        _ => requires_constant_calling = true,
    }
    Ok(requires_constant_calling)
}

/// `PartitionManager::getGroundOrStructureHeight`: the ground's height
/// plus the tallest `STRUCTURE`'s height above its position within one
/// unit of the point, measured from the objects' bounding spheres in the
/// 2D.
fn ground_or_structure_height(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    x: f32,
    y: f32,
) -> io::Result<f32> {
    let terrain = ground_height(ctx.terrain, x, y);
    let structures = objects_in_range_of_position_2d(list, [x, y, terrain], 1.0, |other| {
        Ok(is_kind_of(
            &ctx.things.templates[list.objects[other].template],
            "STRUCTURE",
        ))
    })?;
    let mut tallest = 0.0;
    for structure in structures {
        let height = max_height_above_position(&list.objects[structure]);
        if height > tallest {
            tallest = height;
        }
    }
    Ok(terrain + tallest)
}

/// `TerrainLogic::getHighestLayerForDestination`, of every bridge: the
/// layer of the wall or bridge under the point nearest below it, else the
/// ground (a point under the ground is on it).
pub(crate) fn highest_layer_for_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
) -> io::Result<u8> {
    let mut best_layer = LAYER_GROUND;
    let mut best_distance = pos[2] - ground_height(ctx.terrain, pos[0], pos[1]);
    let wall_height = list.pathfinder.wall_height;
    if best_distance > wall_height / 2.0 && list.pathfinder.is_point_on_wall(pos[0], pos[1]) {
        let delta = pos[2] - wall_height;
        if delta >= 0.0 && delta.abs() < best_distance.abs() {
            best_layer = LAYER_WALL;
            best_distance = delta;
        }
    }
    // From the list's head, the newest bridge.
    for bridge in list.bridges.iter().rev() {
        if bridge.is_point_on_bridge(pos[0], pos[1]) {
            let delta = pos[2] - bridge.bridge_height(pos[0], pos[1])?;
            if delta >= 0.0 && delta.abs() < best_distance.abs() {
                best_layer = bridge.layer;
                best_distance = delta;
            }
        }
    }
    Ok(best_layer)
}

/// `Thing::getHeightAboveTerrain` of an object: its height above its
/// layer (`Object::calculateHeightAboveTerrain`), cached until its position
/// is set again. `isAboveTerrain` and `isSignificantlyAboveTerrain` read
/// this, so they keep the height from before the terrain under a unit was
/// flattened or its layer changed, until it next moves.
pub(crate) fn height_above_terrain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<f32> {
    let o = &list.objects[object];
    if let Some(height) = o.altitude_cache.get() {
        return Ok(height);
    }
    let [x, y, z] = o.position;
    let height = z - clipped_layer_height(&list.bridges, &list.pathfinder, ctx, x, y, o.layer)?;
    o.altitude_cache.set(Some(height));
    Ok(height)
}

/// `W3DTerrainLogic::getLayerHeight`, clipped: the ground's height, or
/// the layer's where the point is on its wall, or on a bridge of its
/// and above the ground.
pub(crate) fn clipped_layer_height(
    bridges: &[crate::terrain::Bridge],
    pathfinder: &crate::pathfind::Pathfinder,
    ctx: &NewObjectContext<'_>,
    x: f32,
    y: f32,
    layer: u8,
) -> io::Result<f32> {
    let height = ground_height(ctx.terrain, x, y);
    if layer == LAYER_GROUND {
        return Ok(height);
    }
    if layer == LAYER_WALL {
        return Ok(if pathfinder.is_point_on_wall(x, y) {
            pathfinder.wall_height
        } else {
            height
        });
    }
    let bridge = bridges
        .iter()
        .rev()
        .find(|b| b.layer == layer && b.is_point_on_bridge(x, y));
    if let Some(bridge) = bridge {
        let bridge_height = bridge.bridge_height(x, y)?;
        if bridge_height > height {
            return Ok(bridge_height);
        }
    }
    Ok(height)
}

/// `W3DTerrainLogic::getLayerHeight` with its default `clip`: only a
/// bridge (or wall) the point is on raises the height above the ground.
pub fn layer_height(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    x: f32,
    y: f32,
    layer: u8,
) -> io::Result<f32> {
    clipped_layer_height(&list.bridges, &list.pathfinder, ctx, x, y, layer)
}

/// `W3DTerrainLogic::getLayerHeight`, unclipped (`clip` false, only
/// `Z_SMOOTH_RELATIVE_TO_HIGHEST_LAYER` asks for it): the ground's height,
/// or a bridge's layer's (its first bridge's, wherever the point is)
/// where it is above the ground; the walls' height on their layer.
pub(crate) fn unclipped_layer_height(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    x: f32,
    y: f32,
    layer: u8,
) -> io::Result<f32> {
    let height = ground_height(ctx.terrain, x, y);
    if layer == LAYER_GROUND {
        return Ok(height);
    }
    if layer == LAYER_WALL {
        return Ok(list.pathfinder.wall_height);
    }
    if let Some(bridge) = list.bridges.iter().rev().find(|b| b.layer == layer) {
        let bridge_height = bridge.bridge_height(x, y)?;
        if bridge_height > height {
            return Ok(bridge_height);
        }
    }
    Ok(height)
}

/// `Locomotor::calcLiftToUseAtPt`: the upward acceleration that brings
/// the object to the preferred height and stops it there, assuming it
/// gets there in a frame, within what its lift (less gravity) and
/// gravity allow, and the vertical speed limit.
fn calc_lift_to_use(
    ctx: &NewObjectContext<'_>,
    locomotor: &Locomotor,
    damage: u8,
    vel_z: f32,
    cur_z: f32,
    preferred: f32,
) -> f32 {
    let loco = template(ctx, locomotor);
    let gravity = ctx.minefield.gravity;
    // IS_CONDITION_BETTER.
    let mut max_gross = if damage < ctx.minefield.movement_penalty_damage_state {
        loco.lift
    } else {
        loco.lift_damaged
    };
    if max_gross > locomotor.max_lift {
        max_gross = locomotor.max_lift;
    }
    let mut max_net = max_gross + gravity;
    if max_net < 0.0 {
        max_net = 0.0;
    }
    let ultra = locomotor.flags & ULTRA_ACCURATE != 0;
    let max_accel = match (ultra, vel_z < 0.0) {
        (true, true) => 2.0 * max_net,
        (true, false) => -2.0 * max_net,
        (false, true) => max_net,
        (false, false) => gravity,
    };
    let desired = if max_accel.abs() > 0.001 {
        let delta_z = preferred - cur_z;
        let brake_dist = vel_z * vel_z / max_accel.abs();
        if brake_dist.abs() > delta_z.abs() {
            max_accel
        } else if vel_z.abs() > loco.speed_limit_z {
            loco.speed_limit_z - vel_z
        } else {
            2.0 * (delta_z - vel_z)
        }
    } else {
        0.0
    };
    let lift = desired - gravity;
    if ultra {
        if lift > 3.0 * max_gross {
            3.0 * max_gross
        } else if lift < -max_gross {
            -max_gross
        } else {
            lift
        }
    } else if lift > max_gross {
        max_gross
    } else if lift < 0.0 {
        0.0
    } else {
        lift
    }
}

/// `PhysicsBehavior::applyMotiveForce`: the force is taken whole (the
/// motive force has expired for it), as an acceleration over the mass,
/// and wakes the physics module next frame unless it is awake; then the
/// object is motive for `MOTIVE_FRAMES`, a third of a second. A force with
/// a NaN component is dropped by `applyForce`, without waking the module,
/// but the object still becomes motive (`ea-PhysicsUpdate.cpp:322-327,
/// 419-424`): a tread locomotor that once stopped on its goal holds a NaN
/// `m_brakingFactor` (0/0), and its next braking force is NaN.
pub(crate) fn apply_motive_force(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    force: [f32; 3],
) {
    let now = ctx.frame;
    if force.iter().any(|f| f.is_nan()) {
        let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
            unreachable!("a physics module");
        };
        p.motive_force_expires = now + MOTIVE_FRAMES;
        return;
    }
    // `applyForce` divides by `getMass`, which adds the contained mass.
    let mass_inv = 1.0 / crate::physics::get_mass(list, ctx, object);
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    p.motive_force_expires = 0;
    for (a, f) in p.accel.iter_mut().zip(force) {
        *a += f * mass_inv;
    }
    let made = &list.objects[object];
    let phase =
        made.modules[module].update_phase(&ctx.things.templates[made.template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        now,
        UPDATE_SLEEP_NONE,
        phase,
    );
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    p.motive_force_expires = now + MOTIVE_FRAMES;
}

/// `AI::findClosestRepulsor`, if repulsors are enabled: the closest object
/// within range that `PartitionFilterRepulsor` allows (one with the
/// repulsor status, or a living enemy: a structure or a unit that is not
/// inert, either able to attack) and that is not
/// stealthed unless detected or disguised.
pub(super) fn closest_repulsor(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    range: f32,
) -> io::Result<Option<usize>> {
    if !ctx.enable_repulsors {
        return Ok(None);
    }
    closest_object(list, object, range, |other| {
        let o = &list.objects[other];
        let repulsor = if o.status & OBJECT_STATUS_REPULSOR != 0 {
            true
        } else if o.effectively_dead
            || relationship(list, ctx, object, other) != Relationship::Enemies
        {
            false
        } else {
            let thing = &ctx.things.templates[o.template];
            if !is_kind_of(thing, "STRUCTURE") && is_kind_of(thing, "INERT") {
                false
            } else {
                mood::is_able_to_attack(list, ctx, other)?
            }
        };
        Ok(repulsor
            && !(o.status & OBJECT_STATUS_STEALTHED != 0
                && o.status & (OBJECT_STATUS_DETECTED | OBJECT_STATUS_DISGUISED) == 0))
    })
}

/// `AIUpdateInterface::getWhichTurretForWeaponSlot`: the first turret with
/// the weapon slot, its angle and its pitch.
pub(crate) fn turret_for_weapon_slot(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    wslot: usize,
) -> Option<(usize, f32, f32)> {
    let module = crate::pathfind::ai_module(list, object)?;
    let data = module_data(list, ctx, object, module).and_then(ModuleData::ai_update)?;
    let state = ai(list, object, module);
    (0..2).find_map(|slot| {
        let turret = state.turrets[slot].as_ref()?;
        let on = data.turrets[slot]
            .as_ref()
            .is_some_and(|t| t.weapon_slots & (1 << wslot) != 0);
        on.then_some((slot, turret.angle, turret.pitch))
    })
}

/// `DozerAIUpdate::update`: the AI update (its sleep ignored), then for a
/// living dozer with no task, the mine clearing weapon set flag, and its
/// primary machine ([`dozer::update_primary`]). It runs every frame.
pub(crate) fn update_dozer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &DozerAiUpdateModuleData,
) -> io::Result<u32> {
    update(list, ctx, object, module)?;
    if list.objects[object].effectively_dead {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if !dozer::has_current_task(list, object, module) {
        set_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
    }
    let bored_range = dozer::dozer_bored_range(list, ctx, object, data.bored_range);
    dozer::update_primary(
        list,
        ctx,
        object,
        module,
        data.repair_health_percent_per_second,
        data.bored_time,
        bored_range,
    )?;
    Ok(UPDATE_SLEEP_NONE)
}

/// `WorkerAIUpdate::update`: the AI update, then the worker machine, which
/// stays acting as a dozer (docking makes it a supply truck, and so would
/// a forced supply run, which is not ported), with no task to check, so
/// its dozer machine updates.
/// Unlike a dozer, it sets no weapon set flag first.
pub(crate) fn update_worker(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &WorkerAiUpdateModuleData,
) -> io::Result<u32> {
    update(list, ctx, object, module)?;
    if list.objects[object].effectively_dead {
        return Ok(UPDATE_SLEEP_NONE);
    }
    // The worker machine; its states' exits, of another signature than
    // the base's, never run.
    let wants = supply::worker_wants_supply_truck(list, object, module);
    let state = ai_mut(list, object, module);
    if !state.worker_as_supply_truck && wants {
        state.worker_as_supply_truck = true;
    } else if state.worker_as_supply_truck
        && !wants
        && state.supply_truck == Some(SupplyTruckState::Busy)
    {
        state.worker_as_supply_truck = false;
    }
    if ai(list, object, module).worker_as_supply_truck {
        supply::update_machine(list, ctx, object, module)?;
        set_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
    } else {
        dozer::update_primary(
            list,
            ctx,
            object,
            module,
            data.repair_health_percent_per_second,
            data.bored_time,
            data.bored_range,
        )?;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `SupplyTruckAIUpdate::update`: the supply truck machine
/// ([`supply::update_machine`]), then the AI update, sleeping the least of
/// the two, which is never longer than the next frame.
pub(crate) fn update_supply_truck(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    supply::update_machine(list, ctx, object, module)?;
    update(list, ctx, object, module)?;
    Ok(UPDATE_SLEEP_NONE)
}

/// `AssaultTransportAIUpdate::beginAssault`: a deploying shot at a victim
/// designates it; the transport keeps its members and orders.
pub(crate) fn begin_assault(list: &mut ObjectList, object: usize, victim: Option<usize>) {
    let Some(victim) = victim else {
        return;
    };
    let Some(module) = crate::pathfind::ai_module(list, object) else {
        return;
    };
    let target = list.objects[victim].id;
    if let Some(state) = ai_mut(list, object, module).assault_transport.as_mut() {
        state.designated_target = target;
    }
}

/// `isMemberWounded`: below the module's `MembersGetHealedAtLifeRatio`.
fn is_member_wounded(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    member: usize,
) -> bool {
    let ratio = match module_data(list, ctx, object, module) {
        Some(ModuleData::AssaultTransportAiUpdate(d)) => d.members_get_healed_at_life_ratio,
        _ => unreachable!("an assault transport"),
    };
    member_health(list, member).is_some_and(|(health, max)| health / max < ratio)
}

/// `isMemberHealthy`: at full health.
fn is_member_healthy(list: &ObjectList, member: usize) -> bool {
    member_health(list, member).is_some_and(|(health, max)| health == max)
}

fn member_health(list: &ObjectList, member: usize) -> Option<(f32, f32)> {
    list.objects[member]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::ActiveBody(body) => Some((body.current_health, body.max_health)),
            _ => None,
        })
}

/// `getAIStateType() == AI_ENTER`.
fn is_entering(list: &ObjectList, member: usize, module: usize) -> bool {
    ai(list, member, module)
        .machine
        .as_ref()
        .is_some_and(|machine| matches!(machine.state, AiStateId::Enter(_)))
}

/// `retrieveMembers`: every outside member not already entering goes
/// back inside.
pub(crate) fn retrieve_assault_members(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let members = {
        let state = ai(list, object, module)
            .assault_transport
            .as_ref()
            .expect("an assault transport");
        state.members.clone()
    };
    for member in members {
        let Some(id) = list.find(member.id) else {
            continue;
        };
        let Some(m) = crate::pathfind::ai_module(list, id) else {
            continue;
        };
        if list.objects[id].contained_by.is_none() && !is_entering(list, id, m) {
            crate::ai::moving::ai_enter(list, ctx, id, m, object, CommandSource::Ai)?;
        }
    }
    Ok(())
}

/// `giveFinalOrders`: a dead transport transfers its attack object or
/// attack move to its members, from the player, and stops them chasing.
fn give_assault_final_orders(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let orders = ai(list, object, module)
        .assault_transport
        .clone()
        .expect("an assault transport");
    for member in &orders.members {
        let Some(id) = list.find(member.id) else {
            continue;
        };
        let Some(m) = crate::pathfind::ai_module(list, id) else {
            continue;
        };
        let designated = list.find(orders.designated_target);
        if let Some(target) = designated.filter(|_| orders.is_attack_object) {
            crate::ai::attack::ai_attack_object_with_max_shots(
                list,
                ctx,
                id,
                m,
                target,
                crate::weapon::NO_MAX_SHOTS_LIMIT,
                CommandSource::Player,
            )?;
        } else if orders.is_attack_move {
            ai_attack_move_to_position(
                list,
                ctx,
                id,
                m,
                orders.attack_move_goal,
                CommandSource::Player,
            )?;
        }
        set_allowed_to_chase(list, member.id, false);
    }
    Ok(())
}

/// `AssaultTransportAIUpdate::update`: a dead one gives its members
/// final orders (it has nothing else to give them) and sleeps forever.
/// Otherwise members dead or commanded by others leave the group (moving
/// the last into the place, which this pass then skips), and passengers
/// join, up to ten, allowed to chase, wounded ones to be healed and, once
/// the first pass has been, new; with a container, later occupants are
/// new members from now on, of any kind (a contain whose list the port
/// does not keep by its contained objects' order). Attacking with only
/// new members (or none) idles it. With a designated target, contained
/// healthy members leave to fight, wounded outside members go back to be
/// healed, and other outside members attack the target; without one, an
/// attack move is reissued or (for an attack-object order) the members
/// return. Then it runs the AI update, every frame.
pub(crate) fn update_assault_transport(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    /// `MAX_TRANSPORT_SLOTS`.
    const MAX_TRANSPORT_SLOTS: usize = 10;
    let assault = |list: &mut ObjectList| {
        ai_mut(list, object, module)
            .assault_transport
            .take()
            .expect("an assault transport")
    };
    if list.objects[object].effectively_dead {
        let state = assault(list);
        ai_mut(list, object, module).assault_transport = Some(state);
        give_assault_final_orders(list, ctx, object, module)?;
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let mut state = assault(list);
    let mut members = std::mem::take(&mut state.members);
    let mut i = 0;
    while i < members.len() {
        let id = members[i].id;
        let gone = list.find(id).is_none_or(|member| {
            list.objects[member].effectively_dead
                || crate::pathfind::ai_module(list, member)
                    .is_some_and(|m| ai(list, member, m).last_command_source != CommandSource::Ai)
        });
        if gone {
            // Move the last real member into this slot, as the original
            // does; the for-loop still advances past it.
            members[i] = *members.last().expect("a member");
            members.pop();
            set_allowed_to_chase(list, id, false);
        }
        i += 1;
    }
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    let has_contain = o.modules.iter().any(|m| match m.kind {
        ModuleKind::Behavior(i) => nuggets[i].name.ends_with(b"Contain"),
        _ => false,
    });
    if has_contain {
        // `contain->getContainedItemsList`: a transport's or garrison's own
        // list, an overlord's (redirected once its portable structure is
        // active), a tunnel's or cave's shared tracker, or the open
        // container's containment order.
        let passengers = group::rider_list(list, ctx, object);
        let ratio = match module_data(list, ctx, object, module) {
            Some(ModuleData::AssaultTransportAiUpdate(d)) => d.members_get_healed_at_life_ratio,
            _ => unreachable!("an assault transport"),
        };
        for passenger in passengers {
            let id = list.objects[passenger].id;
            if members.iter().any(|m| m.id == id) {
                continue;
            }
            if members.len() < MAX_TRANSPORT_SLOTS {
                set_allowed_to_chase(list, id, true);
                let wounded =
                    member_health(list, passenger).is_some_and(|(h, max)| h / max < ratio);
                members.push(AssaultMember {
                    id,
                    healing: wounded,
                    new_member: state.new_occupants_are_new_members,
                });
            }
        }
        state.new_occupants_are_new_members = true;
    }
    let pointless = list.objects[object].status & OBJECT_STATUS_IS_ATTACKING != 0
        && members.iter().all(|m| m.new_member);
    state.members = members;
    ai_mut(list, object, module).assault_transport = Some(state);
    if pointless {
        // `isAttackPointless`: attacking with only new members (or none)
        // idles the transport from the AI and returns before the base
        // update. `privateIdle` also idles its contained riders.
        idle_with_riders(list, ctx, object, CommandSource::Ai)?;
        return Ok(UPDATE_SLEEP_NONE);
    }

    // Reacquire the designated target; a dead one counts as none.
    let orders = ai(list, object, module)
        .assault_transport
        .clone()
        .expect("an assault transport");
    let designated = list
        .find(orders.designated_target)
        .filter(|&target| !list.objects[target].effectively_dead);
    if let Some(target) = designated {
        // Look for members not currently attacking this target.
        for member in &orders.members {
            let Some(id) = list.find(member.id) else {
                continue;
            };
            let Some(m) = crate::pathfind::ai_module(list, id) else {
                continue;
            };
            let contained = list.objects[id].contained_by.is_some();
            let wounded = is_member_wounded(list, ctx, object, module, id);
            if contained && is_member_healthy(list, id) && !member.new_member {
                // This contained member is healthy, so it exits to fight;
                // new members are exempt.
                crate::ai::deliver::ai_exit_from(list, ctx, id, m, CommandSource::Ai, None)?;
            }
            if !contained {
                if wounded {
                    if !is_entering(list, id, m) {
                        // Wounded members go back to be healed.
                        crate::ai::moving::ai_enter(list, ctx, id, m, object, CommandSource::Ai)?;
                    }
                } else if !ai(list, id, m).is_moving()
                    && crate::ai::attack::goal_object(list, id, m) != list.objects[target].id
                {
                    // Outside and waiting: attack the designated target.
                    crate::ai::attack::ai_attack_object_with_max_shots(
                        list,
                        ctx,
                        id,
                        m,
                        target,
                        crate::weapon::NO_MAX_SHOTS_LIMIT,
                        CommandSource::Ai,
                    )?;
                }
            }
        }
    } else if orders.is_attack_move {
        let moving = ai(list, object, module)
            .machine
            .as_ref()
            .is_some_and(|machine| matches!(machine.state, AiStateId::AttackMoveTo(_)));
        if !moving {
            // Continue towards the attack-move area.
            ai_attack_move_to_position(
                list,
                ctx,
                object,
                module,
                orders.attack_move_goal,
                CommandSource::Ai,
            )?;
        }
    } else if orders.is_attack_object {
        retrieve_assault_members(list, ctx, object, module)?;
    }
    update(list, ctx, object, module)?;
    Ok(UPDATE_SLEEP_NONE)
}

/// `AIUpdateInterface::privateIdle`'s contain loop, which an `aiIdle`
/// reaches through `aiDoCommand`: the object enters idle from the source,
/// then each contained rider with an AI idles from the same source.
fn idle_with_riders(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    source: CommandSource,
) -> io::Result<()> {
    // `aiIdle`'s dispatch: a projectile's `privateIdle` returns at once,
    // and the dead or a computer player's sleeping units do not listen.
    let o = &list.objects[object];
    if o.effectively_dead
        || is_kind_of(&ctx.things.templates[o.template], "PROJECTILE")
        || o.modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .is_none()
    {
        return Ok(());
    }
    let module = crate::pathfind::ai_module(list, object).expect("an AI module");
    if moving::is_computer_controlled(list, ctx, object)
        && ai(list, object, module).attitude == AI_SLEEP
    {
        return Ok(());
    }
    crate::ai_player::ai_idle_from(list, ctx, object, source)
}

/// `setAllowedToChase`, on what still exists and has an AI.
fn set_allowed_to_chase(list: &mut ObjectList, id: crate::object::ObjectId, allowed: bool) {
    if let Some(member) = list.find(id) {
        if let Some(m) = crate::pathfind::ai_module(list, member) {
            ai_mut(list, member, m).allowed_to_chase = allowed;
        }
    }
}

/// `AI::findClosestEnemy` with no qualifiers or attack priorities: the
/// partition's closest object within the range (bounding spheres across
/// the ground) that is a living enemy on the map exactly when the unit is
/// that is attackable, not a building the unit does not acquire
/// ([`rejects_building`]) and not stealthed and undetected
/// ([`stealthed_and_undetected`]).
pub(crate) fn find_closest_enemy(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    range: f32,
) -> io::Result<Option<usize>> {
    closest_object(list, object, range, |other| {
        let o = &list.objects[other];
        Ok(!o.effectively_dead
            && o.off_map == list.objects[object].off_map
            && relationship(list, ctx, object, other) == Relationship::Enemies
            && !is_kind_of(&ctx.things.templates[o.template], "UNATTACKABLE")
            && !rejects_building(list, ctx, object, other)?
            && !stealthed_and_undetected(list, ctx, object, other)?)
    })
}

/// `AI::findClosestAlly` with no qualifiers: the closest object that is
/// not a building, an ally, alive and on the map exactly when the unit is.
pub(crate) fn find_closest_ally(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    range: f32,
) -> io::Result<Option<usize>> {
    closest_object(list, object, range, |other| {
        let o = &list.objects[other];
        Ok(!rejects_building(list, ctx, object, other)?
            && relationship(list, ctx, object, other) == Relationship::Allies
            && !o.effectively_dead
            && o.off_map == list.objects[object].off_map)
    })
}

/// Whether the object has a contain module (`getContain`).
fn has_contain(ctx: &NewObjectContext<'_>, object: &crate::object::Object) -> bool {
    ctx.things.templates[object.template]
        .behavior_modules
        .iter()
        .any(|m| m.name.ends_with(b"Contain"))
}

/// The object's `GarrisonContain` state, if its contain module is one.
fn garrison_state(list: &ObjectList, object: usize) -> Option<&crate::contain::GarrisonState> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Garrison(state) => Some(&**state),
            _ => None,
        })
}

/// `TeamPrototype::getControllingPlayer`: the team's owning player.
fn team_controlling_player(ctx: &NewObjectContext<'_>, team: usize) -> Option<usize> {
    let team = ctx.teams.teams.get(team)?;
    ctx.teams.prototypes.get(team.prototype).map(|p| p.owner)
}

/// `Player::getRelationship(const Team*)`: the player's own override of that
/// team first, then its override of the team's controlling player, else
/// neutral. Only the player's maps are consulted; its team's overrides are
/// not ([`team_relationship_to_default_team`]).
fn player_relationship_to_default_team(
    ctx: &NewObjectContext<'_>,
    from: usize,
    to: usize,
) -> Relationship {
    let Some(to_team) = ctx.players.players.get(to).and_then(|p| p.default_team) else {
        return Relationship::Neutral;
    };
    let Some(to_owner) = ctx
        .teams
        .teams
        .get(to_team)
        .and_then(|team| ctx.teams.prototypes.get(team.prototype))
        .map(|p| p.owner)
    else {
        return Relationship::Neutral;
    };
    let player = &ctx.players.players[from];
    player
        .team_relations
        .get(&to_team)
        .or_else(|| player.relations.get(&to_owner))
        .copied()
        .unwrap_or(Relationship::Neutral)
}

/// `GarrisonContain::getApparentControllingPlayer`: None for a container
/// that is not a garrison, whose base `OpenContain` returns NULL. A garrison
/// whose riders are all stealthed (the `STEALTH_GARRISON` kind, as
/// `getStealthUnitsContained` counts them) with the first undetected hides
/// its current controller from players it is not allied with and shows the
/// team it had before its first rider instead.
fn apparent_controlling_player(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    observing: usize,
) -> Option<usize> {
    let state = garrison_state(list, object)?;
    let current = controlling_player(list, ctx, object);
    let hidden = !state.contain.contained.is_empty()
        && state.contain.stealth_units_contained == state.contain.contained.len() as i32
        && state
            .contain
            .contained
            .first()
            .is_some_and(|&first| list.objects[first].status & OBJECT_STATUS_DETECTED == 0);
    if hidden
        && player_relationship_to_default_team(ctx, current, observing) != Relationship::Allies
    {
        // The original returns `m_originalTeam->getControllingPlayer()`
        // even if that is NULL; the callers fall back as the original does.
        if let Some(original_team) = state.original_team {
            return team_controlling_player(ctx, original_team);
        }
    }
    Some(current)
}

/// `Team::getRelationship` toward the default team of a player: the team's
/// overrides toward that team and its player, then its controlling player's
/// overrides toward the team, before that player's view of the other. This
/// is `m_self->getTeam()->getRelationship(otherPlayer->getDefaultTeam())`,
/// not `Player::getRelationship` ([`player_relationship_to_default_team`]).
fn team_relationship_to_default_team(
    ctx: &NewObjectContext<'_>,
    from_team: usize,
    to: usize,
) -> Relationship {
    let Some(to_team) = ctx.players.players.get(to).and_then(|p| p.default_team) else {
        return Relationship::Neutral;
    };
    let Some(team) = ctx.teams.teams.get(from_team) else {
        return Relationship::Neutral;
    };
    let Some(owner) = ctx.teams.prototypes.get(team.prototype).map(|p| p.owner) else {
        return Relationship::Neutral;
    };
    // `Team::getRelationship` asks the other team's controlling player.
    let Some(to_owner) = ctx
        .teams
        .teams
        .get(to_team)
        .and_then(|team| ctx.teams.prototypes.get(team.prototype))
        .map(|p| p.owner)
    else {
        return Relationship::Neutral;
    };
    if let Some(&relation) = team
        .team_relations
        .get(&to_team)
        .or_else(|| team.player_relations.get(&to_owner))
    {
        return relation;
    }
    player_relationship_to_default_team(ctx, owner, to)
}

/// `PartitionFilterRejectBuildings`, rejecting: only structures. A
/// computer player acquires its enemies' buildings; anyone else only base
/// defenses and garrisons able to attack. A garrison appears to be
/// controlled by its original team while its riders are hidden
/// ([`apparent_controlling_player`]), and a garrison holding anyone is able
/// to attack (`Object::isAbleToAttack`).
pub(crate) fn rejects_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    let o = &list.objects[other];
    let thing = &ctx.things.templates[o.template];
    if !is_kind_of(thing, "STRUCTURE") {
        return Ok(false);
    }
    let mine = controlling_player(list, ctx, object);
    let theirs = apparent_controlling_player(list, ctx, other, mine)
        .unwrap_or_else(|| controlling_player(list, ctx, other));
    if player_relationship_to_default_team(ctx, mine, theirs) != Relationship::Enemies {
        return Ok(true);
    }
    if ctx.players.players[mine].player_type == PlayerType::Computer
        || is_kind_of(thing, "FS_BASE_DEFENSE")
    {
        return Ok(false);
    }
    if has_contain(ctx, o) && mood::is_able_to_attack(list, ctx, other)? {
        return Ok(false);
    }
    Ok(true)
}

/// `PartitionFilterStealthedAndUndetected`, of the objects it hides: a
/// stealthed and undetected one, not a disguiser; a disguiser is hidden
/// unless its look is an enemy's; and a container is hidden when all its
/// riders are stealthed (`getStealthUnitsContained`) with the first
/// undetected and its apparent controller is an enemy. The original reads
/// past the end of an empty container's list, taken as nothing, so an empty
/// one is not hidden.
fn stealthed_and_undetected(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    let o = &list.objects[other];
    if o.status & OBJECT_STATUS_STEALTHED != 0 && o.status & OBJECT_STATUS_DETECTED == 0 {
        if !is_kind_of(&ctx.things.templates[o.template], "DISGUISER") {
            return Ok(true);
        }
        if o.status & OBJECT_STATUS_DISGUISED != 0 {
            let disguise = o.modules.iter().find_map(|m| match &m.state {
                ModuleState::Stealth {
                    disguise_as_template,
                    disguise_as_player_index,
                    ..
                } => Some((disguise_as_template.is_some(), *disguise_as_player_index)),
                _ => None,
            });
            if let Some((true, index)) = disguise {
                // `StealthUpdate::isDisguised` is whether a template is set;
                // the player list lookup is NULL for an index out of range.
                if let Ok(index) = usize::try_from(index) {
                    if index < ctx.players.players.len() {
                        let ours = controlling_player(list, ctx, object);
                        return Ok(player_relationship_to_default_team(ctx, ours, index)
                            != Relationship::Enemies);
                    }
                }
            }
        }
        return Ok(false);
    }
    if let Some(state) = garrison_state(list, other) {
        let contained = &state.contain.contained;
        if state.contain.stealth_units_contained == contained.len() as i32 {
            if let Some(&first) = contained.first() {
                if list.objects[first].status & OBJECT_STATUS_DETECTED == 0 {
                    let ours = controlling_player(list, ctx, object);
                    if let Some(apparent) = apparent_controlling_player(list, ctx, other, ours) {
                        if team_relationship_to_default_team(
                            ctx,
                            list.objects[object].team,
                            apparent,
                        ) == Relationship::Enemies
                        {
                            return Ok(true);
                        }
                    }
                }
            }
        }
    }
    Ok(false)
}

/// `TerrainLogic::getWaypointByID`, as an index into the terrain's
/// waypoints.
fn waypoint_by_id(ctx: &NewObjectContext<'_>, id: u32) -> Option<usize> {
    let ways = ctx.terrain.map_or(&[][..], |t| t.waypoints);
    ways.iter().position(|w| w.id == id)
}

/// `RailedTransportAIUpdate::update`: its paths are found the first time
/// (`loadWaypointData`: for each of 32 slots, the waypoints named the
/// prefix with `Start` and `End` and the slot's two-digit number, the
/// first of each name, found by `getWaypointByName`). Then the AI update,
/// and its current locomotor is ultra accurate. With no path yet, it
/// follows the path to the end closest to it (`pickAndMoveToInitialLocation`,
/// over the first slots, as many as were found) and is in transit; in
/// transit, within 5 of that end or idle, it no longer is. It does not
/// sleep. The dock it opens and closes is not kept.
pub(crate) fn update_railed_transport(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &RailedTransportAiUpdateModuleData,
) -> io::Result<u32> {
    let railed = ai(list, object, module)
        .railed
        .as_ref()
        .expect("a railed transport's state");
    if !railed.waypoint_data_loaded {
        let ways = ctx.terrain.map_or(&[][..], |t| t.waypoints);
        let find = |name: Vec<u8>| ways.iter().find(|w| w.name == name).map(|w| w.id);
        let mut paths = [(0, 0); 32];
        let mut num_paths = 0;
        for (i, path) in paths.iter_mut().enumerate() {
            let name = |end: &str| {
                let mut n = data.path_prefix_name.clone();
                n.extend_from_slice(format!("{end}{:02}", i + 1).as_bytes());
                n
            };
            if let (Some(start), Some(end)) = (find(name("Start")), find(name("End"))) {
                *path = (start, end);
                num_paths += 1;
            }
        }
        let railed = ai_mut(list, object, module)
            .railed
            .as_mut()
            .expect("a railed transport's state");
        railed.paths = paths;
        railed.num_paths = num_paths;
        railed.waypoint_data_loaded = true;
    }
    update(list, ctx, object, module)?;
    let state = ai_mut(list, object, module);
    if let Some(i) = state.current_locomotor {
        state.locomotor_set.locomotors[i].flags |= ULTRA_ACCURATE;
    }
    let railed = state.railed.clone().expect("a railed transport's state");
    if railed.current_path == -1 && railed.num_paths > 0 {
        let position = list.objects[object].position;
        let ways = ctx.terrain.map_or(&[][..], |t| t.waypoints);
        let mut closest = None;
        let mut closest_dist = 99_999_999.9_f32;
        for (i, &(_, end)) in railed.paths[..railed.num_paths as usize].iter().enumerate() {
            if let Some(w) = waypoint_by_id(ctx, end) {
                let l = ways[w].location;
                let v = [l[0] - position[0], l[1] - position[1], l[2] - position[2]];
                let dist = f64::from(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() as f32;
                if dist < closest_dist {
                    closest_dist = dist;
                    closest = Some((i, w));
                }
            }
        }
        if let Some((path, waypoint)) = closest {
            moving::ai_follow_waypoint_path(
                list,
                ctx,
                object,
                module,
                waypoint,
                CommandSource::Ai,
            )?;
            let railed = ai_mut(list, object, module)
                .railed
                .as_mut()
                .expect("a railed transport's state");
            railed.current_path = path as i32;
            railed.in_transit = true;
        } else {
            // `pickAndMoveToInitialLocation` asserts a path end was found
            // and follows the null waypoint: an immobile or disabled object
            // stays; otherwise the machine is cleared and the follow
            // state's null entry fails into idle, without `privateIdle`'s
            // contained riders. The current path stays invalid; the transit
            // check below leaves transit. The community tree still reads
            // `m_path[-1]` first (retail's undefined read).
            let o = &list.objects[object];
            let mobile =
                !is_kind_of(&ctx.things.templates[o.template], "IMMOBILE") && o.disabled_mask == 0;
            if mobile {
                moving::clear_for_command(list, ctx, object, module, CommandSource::Ai)?;
                moving::enter_idle(list, ctx, object, module);
            }
            ai_mut(list, object, module)
                .railed
                .as_mut()
                .expect("a railed transport's state")
                .in_transit = true;
        }
    }
    let railed = ai(list, object, module)
        .railed
        .clone()
        .expect("a railed transport's state");
    if railed.in_transit {
        let end = usize::try_from(railed.current_path)
            .ok()
            .and_then(|path| railed.paths.get(path))
            .map(|&(_, end)| end);
        let waypoint = end.and_then(|end| waypoint_by_id(ctx, end));
        // The community guard: no waypoint to arrive at leaves transit.
        let Some(w) = waypoint else {
            ai_mut(list, object, module)
                .railed
                .as_mut()
                .expect("a railed transport's state")
                .in_transit = false;
            return Ok(UPDATE_SLEEP_NONE);
        };
        let l = ctx.terrain.map_or(&[][..], |t| t.waypoints)[w].location;
        let p = list.objects[object].position;
        let v = [l[0] - p[0], l[1] - p[1], l[2] - p[2]];
        let dist = f64::from(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() as f32;
        if dist <= 5.0 || crate::ai::is_idle_now(list, object, module) {
            ai_mut(list, object, module)
                .railed
                .as_mut()
                .expect("a railed transport's state")
                .in_transit = false;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `RailedTransportAIUpdate::aiDoCommand`: a player's command is ignored
/// before the base command. The port has the same filter in
/// [`moving`](crate::ai::moving); tightening takes the base command
/// directly, so it repeats the small name test.
fn railed_transport_ignores_player_command(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> bool {
    if source != CommandSource::Player {
        return false;
    }
    let o = &list.objects[object];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    ctx.things.templates[o.template].behavior_modules[i]
        .name
        .as_slice()
        == b"RailedTransportAIUpdate"
}

/// `AIUpdateInterface::setGoalPositionClipped`: a player's position is kept
/// half a partition cell inside the map's extent, or an aircraft above the
/// terrain its locomotor's preferred height from the edge
/// (`reference/.../AIUpdate.cpp:352-394`). This is the same rule as
/// [`moving`](crate::ai::moving)'s private helper, repeated because the
/// tighten command enters its state without going through `aiMoveToPosition`.
fn tighten_goal_position_clipped(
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
        if is_kind_of(
            &ctx.things.templates[list.objects[object].template],
            "AIRCRAFT",
        ) && chase::is_significantly_above_terrain(list, ctx, object)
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

/// `AIUpdateInterface::aiTightenToPosition`, through `aiDoCommand` and
/// `privateTightenToPosition` (`reference/.../AIUpdate.cpp:2664-2665,
/// 3166-3175`): a dead, sleeping or command-forbidden unit stays; an
/// immobile or disabled one does too; otherwise the machine is cleared,
/// its goal object dropped and its goal position the clipped one, and the
/// unit enters `AI_MOVE_AND_TIGHTEN`.
///
/// `AIMoveAndTightenState::onEnter` gives up the old goal and asks for an
/// approach path (`findClosestPath`, its cost counted at 0.2) to the
/// unadjusted goal.
pub(crate) fn ai_tighten_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    // `DozerAIUpdate::aiDoCommand` and `WorkerAIUpdate::aiDoCommand` clear
    // this before they ask whether the command is allowed.
    let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    let name = ctx.things.templates[list.objects[object].template].behavior_modules[i]
        .name
        .as_slice();
    let dozer = name == b"DozerAIUpdate" || name == b"WorkerAIUpdate";
    if dozer {
        list.objects[object].module_conditions &=
            !crate::art::condition_bit("ACTIVELY_CONSTRUCTING");
    }

    // `AIUpdateInterface::aiDoCommand` -> `isAllowedToRespondToAiCommands`.
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    if moving::is_computer_controlled(list, ctx, object)
        && ai(list, object, module).attitude == AI_SLEEP
    {
        return Ok(());
    }
    if source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands)
    {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    if dozer && source == CommandSource::Player {
        crate::ai::dozer::cancel_current_task(list, ctx, object)?;
    }
    // `Object::isMobile`.
    let o = &list.objects[object];
    if is_kind_of(&ctx.things.templates[o.template], "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    let goal = tighten_goal_position_clipped(list, ctx, object, module, pos, source);
    // The port's `AiCommand` has no tighten variant, so a module that
    // defers commands (a jet, Chinook, hacker or flight deck) takes the
    // base move and replays that instead.
    if jet::intercept_command(list, ctx, object, module, AiCommand::MoveTo(goal), source)? {
        return Ok(());
    }

    // `StateMachine::clear` and `setState` are refused while the machine is
    // locked; `setGoalPosition` is not.
    let locked = ai(list, object, module).chinook.is_none()
        && matches!(
            ai(list, object, module).machine.as_ref().map(|m| &m.state),
            Some(AiStateId::MoveAndEvacuate(_) | AiStateId::MoveAndDelete(_))
        );
    if locked {
        let machine = moving::machine(list, object, module);
        machine.goal_object = INVALID_ID;
        machine.goal_position = goal;
        ai_mut(list, object, module).last_command_source = source;
        return Ok(());
    }

    moving::exit_state_to_clear(list, ctx, object, module)?;
    {
        let machine = moving::machine(list, object, module);
        machine.goal_position = [0.0; 3];
        machine.goal_object = INVALID_ID;
    }
    moving::wake_up_now(list, ctx, object, module);
    moving::machine(list, object, module).goal_position = goal;
    // `AIMoveAndTightenState::onEnter` gives up the old goal before it asks
    // for the approach path.
    remove_goal(list, ctx, object)?;

    // `AIUpdateInterface::requestApproachPath`: a final goal, not an attack
    // or safe path; asking again within three frames waits two seconds.
    {
        let state = ai_mut(list, object, module);
        state.requested_destination = goal;
        state.is_final_goal = true;
        state.is_attack_path = false;
        state.requested_victim = INVALID_ID;
        state.is_approach_path = true;
        state.is_safe_path = false;
        state.waiting_for_path = true;
        if state.path_timestamp > ctx.frame.wrapping_sub(3) {
            state.queue_for_path_frame = ctx.frame + 2 * moving::LOGICFRAMES_PER_SECOND;
        } else {
            let id = list.objects[object].id;
            queue_for_path(list, id);
        }
    }

    // `AIInternalMoveToState::onEnter`, the destination not adjusted until
    // the approach path arrives; `AIMoveAndTightenState::computePath` keeps
    // the path asked for rather than asking again.
    let mut move_to = moving::new_move_to(list, object, module, goal, false);
    moving::internal_on_enter_before_path(list, ctx, object, module, &mut move_to)?;
    moving::internal_on_enter_after_path(list, ctx, object, module);
    ai_mut(list, object, module).last_command_source = source;
    let machine = moving::machine(list, object, module);
    machine.sleep_till = 0;
    machine.state = AiStateId::MoveAndTighten(Box::new(crate::module::MoveAndTightenState {
        move_to,
        ok_to_repath_times: 1,
        check_for_path: true,
    }));
    moving::wake_up_now(list, ctx, object, module);
    if dozer && source == CommandSource::Player {
        // When a player issues commands, the dozer re-evaluates what it is
        // doing (`DozerAIUpdate::aiDoCommand`'s default arm).
        crate::ai::dozer::reset_primary_machine(list, ctx, object);
    }
    Ok(())
}

/// `AIUpdateInterface::getGoalObject`: `StateMachine::getGoalObject` returns
/// the object the machine's goal was set to. The port keeps it in the state
/// for an attack, an exit, an enter and a dock; every other state keeps it on
/// the machine.
pub(crate) fn machine_goal_object(
    list: &ObjectList,
    object: usize,
    module: usize,
) -> crate::object::ObjectId {
    let machine = ai(list, object, module)
        .machine
        .as_ref()
        .expect("a machine");
    match &machine.state {
        AiStateId::Attack(attack) => attack.goal,
        AiStateId::Exit { goal } => *goal,
        AiStateId::Enter(enter) => enter.goal,
        AiStateId::Dock(dock) => dock.goal,
        _ => machine.goal_object,
    }
}
