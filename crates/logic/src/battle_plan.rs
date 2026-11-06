// Based on EA's BattlePlanUpdate.cpp and AIUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `BattlePlanUpdate`: an American strategy center's battle plans,
//! unpacked, active and packed as the player picks them.

use crate::demo_trap::WEAPONSET_VETERAN;
use crate::module::ModuleState;
use crate::object::{find_weapon_template_set, NewObjectContext, ObjectList};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::module_data;
use iron_dunes_data::module::{BattlePlanUpdateModuleData, ModuleData};
use std::io;

/// A `BattlePlanUpdate`'s state: `m_status`, `m_currentPlan` (the plan the
/// building shows, which keeps packing until idle clears it),
/// `m_desiredPlan` (the plan the special power's command picks), and
/// `m_invalidSettings`. Its bonuses, vision object and the plan
/// affecting the army change only once a plan is picked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BattlePlan {
    pub status: TransitionStatus,
    pub current_plan: Option<Plan>,
    pub desired_plan: Option<Plan>,
    pub next_ready_frame: u32,
    pub invalid_settings: bool,
}

/// `TransitionStatus`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TransitionStatus {
    #[default]
    Idle,
    Unpacking,
    Active,
    Packing,
}

/// `BattlePlanStatus`, but `PLANSTATUS_NONE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Bombardment,
    HoldTheLine,
    SearchAndDestroy,
}

/// `BattlePlanUpdate::onObjectCreated`: without a special power
/// template its settings are invalid. Otherwise (the special power
/// module it finds and its sounds aside) the veteran weapon set flag,
/// which changes the weapon set (the current weapon back to primary);
/// with an AI, the primary weapon is locked until it is empty, as the
/// object's weapons (not modelled) would hold; then `enableTurret`
/// turns off the turret of the current weapon
/// (`getWhichTurretForCurWeapon`: the first turret whose slots include
/// the current weapon, if the set has a weapon there).
pub(crate) fn on_object_created(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    ai_module: Option<usize>,
    data: &BattlePlanUpdateModuleData,
) {
    let o = &mut list.objects[object];
    if data.special_power.is_none() {
        let ModuleState::BattlePlan(plan) = &mut o.modules[module].state else {
            unreachable!("a BattlePlanUpdate");
        };
        plan.invalid_settings = true;
        return;
    }
    o.weapon_set_flags |= WEAPONSET_VETERAN;
    let Some(ai_module) = ai_module else {
        return;
    };
    set_turret_enabled(list, ctx, object, ai_module, false);
}

/// The `m_*PlanAnimationFrames` of a plan.
fn animation_frames(data: &BattlePlanUpdateModuleData, plan: Plan) -> u32 {
    match plan {
        Plan::Bombardment => data.bombardment_plan_animation_frames,
        Plan::HoldTheLine => data.hold_the_line_plan_animation_frames,
        Plan::SearchAndDestroy => data.search_and_destroy_plan_animation_frames,
    }
}

/// `BattlePlanUpdate::setStatus`: the animation length decides when the
/// next transition runs. Idle clears the current plan and waits for the
/// next desired one; unpacking and packing wait for their plan's
/// animation (the plan being packed is still current); active changes no
/// ready frame. The plan's army bonuses are not modelled, so its
/// `setBattlePlan` calls do nothing.
fn set_status(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &BattlePlanUpdateModuleData,
    new_status: TransitionStatus,
) {
    let now = ctx.frame;
    let ModuleState::BattlePlan(plan) = &mut list.objects[object].modules[module].state else {
        unreachable!("a BattlePlanUpdate");
    };
    match new_status {
        TransitionStatus::Idle => {
            plan.current_plan = None;
            plan.next_ready_frame = now.wrapping_add(data.transition_idle_frames);
        }
        TransitionStatus::Unpacking | TransitionStatus::Packing => {
            if let Some(current) = plan.current_plan {
                plan.next_ready_frame = now.wrapping_add(animation_frames(data, current));
            }
        }
        TransitionStatus::Active => {}
    }
    plan.status = new_status;
}

/// `AIUpdateInterface::getWhichTurretForCurWeapon`: the first turret whose
/// controlled weapon slots include the object's current weapon slot, when
/// the current weapon set has a weapon there. `onObjectCreated` has already
/// switched to the veteran set, so its current weapon is the primary.
fn turret_for_current_weapon(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Option<usize> {
    let o = &list.objects[object];
    let template = &ctx.things.templates[o.template];
    let current = o.weapon_set.current;
    find_weapon_template_set(template, o.weapon_set_flags)
        .and_then(|set| template.weapon_sets[set].weapons[current])?;
    let data = module_data(list, ctx, object, module).and_then(ModuleData::ai_update)?;
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    (0..2).find(|&slot| {
        ai.turrets[slot].is_some()
            && data.turrets[slot]
                .as_ref()
                .is_some_and(|t| t.weapon_slots & (1 << current) != 0)
    })
}

/// `TurretAI::setTurretEnabled`, of the current weapon's turret: enabling a
/// disabled turret wakes it now (`m_sleepUntil = getFrame()`). An AI
/// without a turret for the current weapon does nothing.
fn set_turret_enabled(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    enable: bool,
) {
    let Some(slot) = turret_for_current_weapon(list, ctx, object, module) else {
        return;
    };
    let now = ctx.frame;
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    let turret = ai.turrets[slot].as_mut().expect("a turret");
    if enable && !turret.enabled {
        turret.sleep_until = now;
    }
    turret.enabled = enable;
}

/// `BattlePlanUpdate::enableTurret` for the current weapon's turret.
fn enable_turret(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, enable: bool) {
    let Some(ai_module) = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
    else {
        return;
    };
    set_turret_enabled(list, ctx, object, ai_module, enable);
}

/// `BattlePlanUpdate::update`, every frame after `m_invalidSettings`: once
/// `m_nextReadyFrame` has come, idle with a desired plan selects it and
/// unpacks; unpacking activates it (a bombardment turns its turret on);
/// active with a different desired plan packs the current one up (EA
/// first recenters a bombardment turret, which is not modelled here);
/// packing goes idle, which clears the current plan and waits
/// `TransitionIdleTime` before unpacking the desired one.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let data = match module_data(list, ctx, object, module) {
        Some(ModuleData::BattlePlanUpdate(data)) => data,
        _ => unreachable!("a BattlePlanUpdate"),
    };
    let (invalid, next_ready, status, desired, current) = {
        let ModuleState::BattlePlan(plan) = &list.objects[object].modules[module].state else {
            unreachable!("a BattlePlanUpdate");
        };
        (
            plan.invalid_settings,
            plan.next_ready_frame,
            plan.status,
            plan.desired_plan,
            plan.current_plan,
        )
    };
    if invalid || ctx.frame < next_ready {
        return Ok(UPDATE_SLEEP_NONE);
    }
    match status {
        TransitionStatus::Idle => {
            if let Some(desired) = desired {
                let ModuleState::BattlePlan(plan) = &mut list.objects[object].modules[module].state
                else {
                    unreachable!("a BattlePlanUpdate");
                };
                plan.current_plan = Some(desired);
                set_status(list, ctx, object, module, data, TransitionStatus::Unpacking);
            }
        }
        TransitionStatus::Unpacking => {
            set_status(list, ctx, object, module, data, TransitionStatus::Active);
            if current == Some(Plan::Bombardment) {
                enable_turret(list, ctx, object, true);
            }
        }
        TransitionStatus::Active => {
            if current != desired {
                set_status(list, ctx, object, module, data, TransitionStatus::Packing);
                if current == Some(Plan::Bombardment) {
                    enable_turret(list, ctx, object, false);
                }
            }
        }
        TransitionStatus::Packing => {
            set_status(list, ctx, object, module, data, TransitionStatus::Idle);
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}
