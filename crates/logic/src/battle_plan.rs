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

/// A `BattlePlanUpdate`'s state: `m_status` and `m_desiredPlan` (the
/// plans the special power's command picks, none yet), and
/// `m_invalidSettings`. Its bonuses, vision object and the plan
/// affecting the army change only once a plan is picked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BattlePlan {
    pub status: TransitionStatus,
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
/// (`getWhichTurretForCurWeapon`: the first turret with the primary
/// slot, if the set has a weapon there).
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
    let template = &ctx.things.templates[o.template];
    let set = find_weapon_template_set(template, o.weapon_set_flags);
    if !set.is_some_and(|s| template.weapon_sets[s].weapons[0].is_some()) {
        return;
    }
    let turrets = &module_data(list, ctx, object, ai_module)
        .and_then(ModuleData::ai_update)
        .expect("AI module data")
        .turrets;
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[ai_module].state else {
        unreachable!("an AI module");
    };
    let on_primary = |t: usize| turrets[t].as_ref().is_some_and(|d| d.weapon_slots & 1 != 0);
    if let Some(turret) = (0..2).find(|&t| ai.turrets[t].is_some() && on_primary(t)) {
        ai.turrets[turret].as_mut().expect("a turret").enabled = false;
    }
}

/// `BattlePlanUpdate::update`, every frame. With invalid settings it
/// does nothing; otherwise once ready, idle with no plan picked, it
/// waits. Unpacking, activating and packing a plan are not ported.
pub(crate) fn update(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let ModuleState::BattlePlan(plan) = &list.objects[object].modules[module].state else {
        unreachable!("a BattlePlanUpdate");
    };
    if plan.invalid_settings || plan.next_ready_frame > ctx.frame {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if plan.status != TransitionStatus::Idle || plan.desired_plan.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a battle plan's transitions are not ported",
        ));
    }
    Ok(UPDATE_SLEEP_NONE)
}
