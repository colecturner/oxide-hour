// Based on EA's DeployStyleAIUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `DeployStyleAIUpdate`: a unit that must unpack to attack and pack to move. It
//! deploys with a victim in range or while idly guarding, and packs up to move,
//! its turrets recentered first if they must be. Packing and unpacking hold its
//! other states in a busy temporary state. Manual animation frames and sounds are
//! the client's. An attack on a position measures its range from the machine's
//! goal position.

use super::attack::{current_template, is_within_attack_range_at, turret_for_current_weapon};
use super::mood::is_within_attack_range;
use super::moving::{machine, set_busy_temporary_state};
use super::{ai, ai_mut, turret, turret_data, turret_enter, turret_exit, update};
use crate::art::condition_bit;
use crate::death::status_bit;
use crate::module::{AiStateId, DeployStage, GuardStage, LocomotorGoalType, TurretState};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::update::UPDATE_SLEEP_NONE;
use oxide_hour_data::module::DeployStyleAiUpdateModuleData;
use std::io;

/// `AIStateMachine::isInAttackState`.
fn is_in_attack_state(list: &mut ObjectList, object: usize, module: usize) -> bool {
    match &machine(list, object, module).state {
        AiStateId::Attack(_) | AiStateId::Hunt(_) => true,
        AiStateId::AttackMoveTo(state) => state.attack.is_some(),
        AiStateId::FollowWaypointPath(state) => state.attack_follow && state.attack.is_some(),
        // A retaliating or tunnel guard's states never say they attack (see
        // `mood::is_in_attack_state`).
        AiStateId::Guard(state) => {
            !state.retaliate && !state.tunnel_network && state.attack.is_some()
        }
        _ => false,
    }
}

/// `AIStateMachine::isInGuardIdleState`: only `AIGuardState` overrides
/// `State::isGuardIdle`, so neither the tunnel network's guard
/// (`AITunnelNetworkGuardState`) nor the retaliating one
/// (`AIGuardRetaliateState`) says it is idle, whatever its sub-state
/// (`AIStateMachine.h`).
fn is_in_guard_idle_state(list: &mut ObjectList, object: usize, module: usize) -> bool {
    matches!(
        &machine(list, object, module).state,
        AiStateId::Guard(state)
            if !state.tunnel_network && !state.retaliate && state.stage == GuardStage::Idle
    )
}

/// `AIUpdateInterface::isTurretInNaturalPosition`.
pub(crate) fn is_turret_in_natural_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> bool {
    if list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return true;
    }
    let data = turret_data(list, ctx, object, module, slot);
    let (angle, pitch) = (data.natural_turret_angle, data.natural_turret_pitch);
    let t = turret(list, object, module, slot);
    t.angle == angle && t.pitch == pitch
}

/// `TurretAI::recenterTurret`, the state change waking the turret.
pub(crate) fn recenter_turret(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: usize,
) -> io::Result<()> {
    turret_exit(list, ctx.frame, object, module, slot);
    turret(list, object, module, slot).state = TurretState::Recenter;
    turret_enter(list, ctx, object, module, slot)?;
    let now = ctx.frame;
    let t = turret(list, object, module, slot);
    t.machine_sleep_till = 0;
    t.sleep_until = now;
    Ok(())
}

/// `AIUpdateInterface::getWhichTurretForCurWeapon`, for the battle plan's
/// own turret checks.
pub(crate) fn current_turret_slot(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Option<usize> {
    turret_for_current_weapon(list, ctx, object, module)
}

/// `TurretAI::setTurretEnabled`, of the current weapon's turret.
fn set_current_turret_enabled(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    enabled: bool,
) {
    let Some(slot) = turret_for_current_weapon(list, ctx, object, module) else {
        return;
    };
    let now = ctx.frame;
    let t = turret(list, object, module, slot);
    if enabled && !t.enabled {
        t.sleep_until = now;
    }
    t.enabled = enabled;
}

/// `DeployStyleAIUpdate::setMyState`. A reversal takes as long as has gone by of
/// what it reverses.
fn set_my_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &DeployStyleAiUpdateModuleData,
    stage: DeployStage,
    reverse: bool,
) -> io::Result<()> {
    let now = ctx.frame;
    let state = ai_mut(list, object, module);
    state.deploy_stage = stage;
    let wait = state.deploy_frame;
    let bit = condition_bit;
    match stage {
        DeployStage::Deploy | DeployStage::Undeploy => {
            state.deploy_frame = if reverse {
                now + data.unpack_time - wait.wrapping_sub(now)
            } else if stage == DeployStage::Deploy {
                now + data.unpack_time
            } else {
                now + data.pack_time
            };
            let o = &mut list.objects[object];
            if stage == DeployStage::Deploy {
                o.module_conditions = (o.module_conditions & !bit("PACKING")) | bit("UNPACKING");
            } else {
                o.status &= !status_bit("DEPLOYED");
                o.module_conditions =
                    (o.module_conditions & !(bit("UNPACKING") | bit("DEPLOYED"))) | bit("PACKING");
                if data.turrets_function_only_when_deployed {
                    set_current_turret_enabled(list, ctx, object, module, false);
                }
            }
            // The per-unit `Deploy` or `Undeploy` sound, following the unit.
            let name: &[u8] = if stage == DeployStage::Deploy {
                b"Deploy"
            } else {
                b"Undeploy"
            };
            let thing = &ctx.things.templates[list.objects[object].template];
            let id = list.objects[object].id;
            list.fx_events.object_per_unit_sound(thing, name, id);
        }
        DeployStage::ReadyToMove => {
            state.deploy_frame = 0;
            list.objects[object].module_conditions &= !bit("PACKING");
        }
        DeployStage::ReadyToAttack => {
            state.deploy_frame = 0;
            let o = &mut list.objects[object];
            o.status |= status_bit!("DEPLOYED");
            o.module_conditions = (o.module_conditions & !bit("UNPACKING")) | bit("DEPLOYED");
            if data.turrets_function_only_when_deployed {
                set_current_turret_enabled(list, ctx, object, module, true);
            }
        }
        DeployStage::AligningTurrets => {
            state.deploy_frame = 0;
            if let Some(slot) = turret_for_current_weapon(list, ctx, object, module) {
                recenter_turret(list, ctx, object, module, slot)?;
            }
        }
    }
    Ok(())
}

/// `DeployStyleAIUpdate::update`, which never sleeps, so as to catch new commands.
pub(crate) fn update_deploy_style(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &DeployStyleAiUpdateModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    let state = ai(list, object, module);
    let current_victim = state.current_victim;
    let is_trying_to_move = state.waiting_for_path || state.path.is_some();
    let victim = list.find(current_victim);
    let is_trying_to_attack = is_in_attack_state(list, object, module);
    let mut is_in_range = false;
    if is_trying_to_attack {
        if let Some(weapon) = current_template(list, ctx, object) {
            if let Some(victim) = victim {
                is_in_range = is_within_attack_range(list, ctx, object, victim, weapon)?;
            } else if current_victim == INVALID_ID
                && list.objects[object].status & status_bit!("IS_ATTACKING") != 0
            {
                // `AIUpdateInterface::getCurrentVictimPos` in an attack on a
                // position: only an invalid victim id means there is no
                // victim object, and the range is then measured to the
                // machine's fixed goal position. An id whose object has
                // already left the lookup is not a position attack.
                let pos = ai(list, object, module)
                    .machine
                    .as_ref()
                    .map_or([0.0; 3], |m| m.goal_position);
                is_in_range = is_within_attack_range_at(list, ctx, object, pos, weapon)?;
            }
        }
    }
    let guard_idle = is_in_guard_idle_state(list, object, module);
    let state = ai(list, object, module);
    let (stage, wait) = (state.deploy_stage, state.deploy_frame);
    if wait != 0 && now >= wait {
        match stage {
            DeployStage::Deploy => {
                let next = DeployStage::ReadyToAttack;
                set_my_state(list, ctx, object, module, data, next, false)?;
            }
            DeployStage::Undeploy => {
                let next = DeployStage::ReadyToMove;
                set_my_state(list, ctx, object, module, data, next, false)?;
            }
            _ => {}
        }
    }
    let state = ai(list, object, module);
    let (stage, wait) = (state.deploy_stage, state.deploy_frame);
    let slot = turret_for_current_weapon(list, ctx, object, module);
    let change = if is_in_range || guard_idle {
        match stage {
            DeployStage::ReadyToMove => Some((DeployStage::Deploy, false)),
            DeployStage::Undeploy if wait != 0 => Some((DeployStage::Deploy, true)),
            DeployStage::AligningTurrets => Some((DeployStage::ReadyToAttack, false)),
            _ => None,
        }
    } else if is_trying_to_move {
        match stage {
            DeployStage::ReadyToAttack => {
                if slot.is_some() && data.turrets_must_center_before_packing {
                    Some((DeployStage::AligningTurrets, false))
                } else {
                    Some((DeployStage::Undeploy, false))
                }
            }
            DeployStage::Deploy if wait != 0 => Some((DeployStage::Undeploy, true)),
            DeployStage::AligningTurrets => match slot {
                Some(slot) if is_turret_in_natural_position(list, ctx, object, module, slot) => {
                    Some((DeployStage::Undeploy, false))
                }
                _ => None,
            },
            _ => None,
        }
    } else {
        None
    };
    if let Some((next, reverse)) = change {
        set_my_state(list, ctx, object, module, data, next, reverse)?;
    }
    match ai(list, object, module).deploy_stage {
        DeployStage::ReadyToMove => {
            if is_trying_to_move {
                list.objects[object].module_conditions |= condition_bit("MOVING");
            }
        }
        DeployStage::ReadyToAttack => {}
        DeployStage::Deploy | DeployStage::Undeploy | DeployStage::AligningTurrets => {
            set_busy_temporary_state(list, ctx, object, module);
            ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::None;
        }
    }
    update(list, ctx, object, module)?;
    Ok(UPDATE_SLEEP_NONE)
}
