// Based on EA's EMPUpdate.cpp, GrantStealthBehavior.cpp,
// WeaponBonusUpdate.cpp, OverchargeBehavior.cpp and ProneUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Update modules dispatched from [`crate::frame`] whose logic lives
//! here rather than in the module's own port.
use crate::body::{self, DamageInfo};
use crate::contain::{contained_items, relationship};
use crate::module::{Helper, ModuleKind, ModuleState};
use crate::object::{NewObjectContext, ObjectList};
use crate::player::Relationship;
use crate::properties;
use crate::stealth;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::module_data;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{
    EmpUpdateModuleData, GrantStealthBehaviorModuleData, ModuleData, OverchargeBehaviorModuleData,
    WeaponBonusUpdateModuleData,
};
use iron_dunes_data::weapon::WEAPON_BONUS_NAMES;
use std::io;

/// `OBJECT_STATUS_NO_ATTACK`, which going prone sets.
const OBJECT_STATUS_NO_ATTACK: u128 = 1 << 6;

/// `EMPUpdate::update`, without the drawable's scale, tint and color
/// flash: the disable attack at the start-fade frame, and death once the
/// life has run out. Every frame.
pub(crate) fn update_emp(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &EmpUpdateModuleData,
) -> io::Result<u32> {
    properties::update_emp(list, ctx, object, module, data)
}

/// Whether a KindOf mask accepts a template: every required bit set and no
/// forbidden bit, as `isKindOfMulti`.
fn kind_of_multi(
    template: &iron_dunes_data::thing::ThingTemplate,
    required: u128,
    forbidden: u128,
) -> bool {
    template.kind_of & required == required && template.kind_of & forbidden == 0
}

/// `GrantStealthBehavior::update`: dead, it sleeps forever. Otherwise the
/// scan radius grows by `RadiusGrowRate`, clamped to `FinalRadius`; every
/// living allied object on the same map status inside that radius of the
/// same kind passes `StealthUpdate::receiveGrant` (not itself). At the
/// final radius it destroys itself, as `TheGameLogic->destroyObject`.
pub(crate) fn update_grant_stealth(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &GrantStealthBehaviorModuleData,
) -> io::Result<u32> {
    if list.objects[object].effectively_dead {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let ModuleState::GrantStealth {
        current_scan_radius,
    } = list.objects[object].modules[module].state
    else {
        unreachable!("a GrantStealthBehavior");
    };
    let mut radius = current_scan_radius + data.radius_grow_rate;
    let this_is_final_scan = radius >= data.final_radius;
    if this_is_final_scan {
        radius = data.final_radius;
    }
    list.objects[object].modules[module].state = ModuleState::GrantStealth {
        current_scan_radius: radius,
    };
    let position = list.objects[object].position;
    let off_map = list.objects[object].off_map;
    let ctx_ref: &NewObjectContext<'_> = ctx;
    let found = crate::partition::objects_in_range_of_position(list, position, radius, |other| {
        let them = &list.objects[other];
        Ok(!them.effectively_dead
            && relationship(list, ctx_ref, object, other) == Relationship::Allies
            && them.off_map == off_map)
    })?;
    for other in found {
        if other == object {
            continue;
        }
        let thing = &ctx.things.templates[list.objects[other].template];
        if !kind_of_multi(thing, data.kind_of, 0) {
            continue;
        }
        let Some(stealth_module) = (0..list.objects[other].modules.len()).find(|&m| {
            matches!(
                module_data(list, ctx, other, m),
                Some(ModuleData::StealthUpdate(_))
            )
        }) else {
            continue;
        };
        stealth::receive_grant(list, ctx, other, stealth_module, true, 0)?;
    }
    if this_is_final_scan {
        crate::destroy::destroy_object(list, ctx, object)?;
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `WeaponBonusUpdate::update`: every `BonusDelay` frames, every living
/// ally on the same map status within `BonusRange` of its position that
/// passes `RequiredAffectKindOf`/`ForbiddenAffectKindOf` takes the
/// temporary weapon bonus, then each such object's contained objects are
/// asked the same in their order (which need not be the container's own
/// kind).
pub(crate) fn update_weapon_bonus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &WeaponBonusUpdateModuleData,
) -> io::Result<u32> {
    let position = list.objects[object].position;
    let off_map = list.objects[object].off_map;
    let ctx_ref: &NewObjectContext<'_> = ctx;
    let found = crate::partition::objects_in_range_of_position(
        list,
        position,
        data.bonus_range,
        |other| {
            let them = &list.objects[other];
            Ok(!them.effectively_dead
                && relationship(list, ctx_ref, object, other) == Relationship::Allies
                && them.off_map == off_map)
        },
    )?;
    let mut targets = Vec::new();
    for other in found {
        targets.push(other);
        if let Some(items) = contained_items(list, other) {
            targets.extend_from_slice(items);
        }
    }
    for target in targets {
        let thing = &ctx.things.templates[list.objects[target].template];
        if kind_of_multi(
            thing,
            data.required_affect_kind_of,
            data.forbidden_affect_kind_of,
        ) {
            do_temp_weapon_bonus(
                list,
                ctx,
                target,
                data.bonus_condition_type,
                data.bonus_duration,
            )?;
        }
    }
    Ok(data.bonus_delay)
}

/// `Object::doTempWeaponBonus` with `TempWeaponBonusHelper::doTempWeaponBonus`:
/// an object with a weapon has the helper; a different condition than the
/// one it holds is cleared first, then the new one is set for `duration`
/// frames, and the helper wakes then to clear it. The drawable's frenzy
/// tint is the client's.
fn do_temp_weapon_bonus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    condition: i32,
    duration: u32,
) -> io::Result<()> {
    let Some(condition) = usize::try_from(condition)
        .ok()
        .filter(|&condition| condition < WEAPON_BONUS_NAMES.len())
    else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a weapon bonus without a condition is not ported",
        ));
    };
    let Some(helper) = list.objects[object]
        .modules
        .iter()
        .position(|module| module.kind == ModuleKind::Helper(Helper::TempWeaponBonus))
    else {
        return Ok(());
    };
    let ModuleState::TempWeaponBonus { current_bonus, .. } =
        list.objects[object].modules[helper].state
    else {
        unreachable!("a TempWeaponBonusHelper");
    };
    if current_bonus >= 0 && current_bonus != condition as i32 {
        list.objects[object].weapon_bonus_condition &= !(1 << current_bonus as u32);
    }
    list.objects[object].weapon_bonus_condition |= 1 << condition as u32;
    list.objects[object].modules[helper].state = ModuleState::TempWeaponBonus {
        current_bonus: condition as i32,
        frame_to_remove: ctx.frame.saturating_add(duration),
    };
    body::wake_module(list, ctx, object, helper, duration);
    Ok(())
}

/// `TempWeaponBonusHelper::update`: its timer has come, so it clears the
/// condition it granted (if any) and sleeps forever.
pub(crate) fn update_temp_weapon_bonus(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let ModuleState::TempWeaponBonus {
        current_bonus,
        frame_to_remove,
    } = list.objects[object].modules[module].state
    else {
        unreachable!("a TempWeaponBonusHelper");
    };
    debug_assert!(frame_to_remove <= ctx.frame);
    if current_bonus >= 0 {
        list.objects[object].weapon_bonus_condition &= !(1 << current_bonus as u32);
    }
    list.objects[object].modules[module].state = ModuleState::TempWeaponBonus {
        current_bonus: -1,
        frame_to_remove: 0,
    };
    Ok(UPDATE_SLEEP_FOREVER)
}

/// `OverchargeBehavior::update`: active, it drains
/// `MaxHealth * HealthPercentToDrainPerSecond / LOGICFRAMES_PER_SECOND`
/// health a frame from itself as `DAMAGE_PENALTY`/`DEATH_NORMAL`, then
/// turns the overcharge off once its health falls below
/// `NotAllowedWhenHealthBelowPercent` of maximum. The local-player message
/// and radar event are the client's. Nothing in this port turns an
/// overcharge on yet, so the constructor's inactive state is the reachable
/// one.
pub(crate) fn update_overcharge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &OverchargeBehaviorModuleData,
) -> io::Result<u32> {
    let ModuleState::Overcharge { active } = list.objects[object].modules[module].state else {
        unreachable!("an OverchargeBehavior");
    };
    if active {
        let (health, max_health) = match list.objects[object].body {
            Some(index) => match list.objects[object].modules[index].state {
                ModuleState::ActiveBody(ref body) => (body.current_health, body.max_health),
                _ => (0.0, 0.0),
            },
            None => (0.0, 0.0),
        };
        let damage_type = DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "PENALTY")
            .expect("a damage type");
        let death_type = DEATH_NAMES
            .iter()
            .position(|&name| name == "NORMAL")
            .expect("a death type");
        let info = DamageInfo {
            damage_type,
            death_type,
            source: Some(object),
            amount: max_health * data.health_percent_to_drain_per_second / 30.0,
            kill: false,
        };
        body::attempt_damage(list, ctx, object, &info)?;
        let health = match list.objects[object].body {
            Some(index) => match list.objects[object].modules[index].state {
                ModuleState::ActiveBody(ref body) => body.current_health,
                _ => health,
            },
            None => health,
        };
        if health < max_health * data.not_allowed_when_health_below_percent {
            list.objects[object].modules[module].state = ModuleState::Overcharge { active: false };
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `ProneUpdate::update`: a positive countdown loses a frame, and at zero
/// the prone model condition and `NO_ATTACK` status clear. Its countdown is
/// only ever started by `goProne`, which the spawn damage callback still
/// stops by name (crates/logic/src/spawn.rs), so a reachable object's
/// countdown is zero. Every frame.
pub(crate) fn update_prone(list: &mut ObjectList, object: usize, module: usize) -> io::Result<u32> {
    let ModuleState::Prone { frames } = list.objects[object].modules[module].state else {
        unreachable!("a ProneUpdate");
    };
    if frames > 0 {
        let frames = frames - 1;
        list.objects[object].modules[module].state = ModuleState::Prone { frames };
        if frames == 0 {
            let o = &mut list.objects[object];
            o.module_conditions &= !crate::art::condition_bit("PRONE");
            o.status &= !OBJECT_STATUS_NO_ATTACK;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}
