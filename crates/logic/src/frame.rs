// Based on EA's GameLogic.cpp, UpdateModule.h, Object.cpp and the update
// modules' own sources; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The objects' part of `GameLogic::update`: the sleepy update modules
//! whose frame has come, each object's disabledness, and the frame count.
//! Module updates that are not ported yet stop the frame with an error
//! naming the module.
use crate::ai;
use crate::module::{slow_death, ModuleKind, ModuleState, AI_UPDATE_MODULES};
use crate::object::{NewObjectContext, ObjectList};
use crate::partition;
use crate::physics;
use crate::update::{UpdateRef, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data, template_mask};
use iron_dunes_data::module::{ModuleData, DISABLED_HELD};
use std::io;

/// `DISABLED_UNDERPOWERED`, `DISABLED_EMP`, `DISABLED_HACKED` and
/// `DISABLED_SUBDUED`.
const DISABLED_HACKED: usize = 1;
const DISABLED_EMP: usize = 2;
const DISABLED_UNDERPOWERED: usize = 6;
const DISABLED_SUBDUED: usize = 10;

/// `DISABLEDMASK_ALL`.
const DISABLED_MASK_ALL: u32 = u32::MAX;

fn unsupported(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// The module's name, as its template gives it, or the helper's.
fn module_name(list: &ObjectList, ctx: &NewObjectContext<'_>, at: UpdateRef) -> String {
    let object = &list.objects[at.object];
    match object.modules[at.module].kind {
        ModuleKind::Behavior(i) => {
            let nuggets = &ctx.things.templates[object.template].behavior_modules;
            String::from_utf8_lossy(&nuggets[i].name).into_owned()
        }
        ModuleKind::Helper(helper) => format!("{helper:?} helper"),
    }
}

/// `getDisabledTypesToProcess`: the disabled types under which the module
/// still updates. Most modules update only when the object is not
/// disabled.
fn disabled_types_to_process(list: &ObjectList, ctx: &NewObjectContext<'_>, at: UpdateRef) -> u32 {
    use crate::module::Helper;
    let object = &list.objects[at.object];
    let ModuleKind::Behavior(i) = object.modules[at.module].kind else {
        return match object.modules[at.module].kind {
            ModuleKind::Helper(
                Helper::FiringTracker
                | Helper::Defection
                | Helper::SubdualDamage
                | Helper::TempWeaponBonus
                | Helper::StatusDamage,
            ) => DISABLED_MASK_ALL,
            _ => 0,
        };
    };
    let name = ctx.things.templates[object.template].behavior_modules[i]
        .name
        .as_slice();
    let data = module_data(list, ctx, at.object, at.module);
    if let Some(ModuleData::ProductionUpdate(d)) = data {
        return d.disabled_types_to_process as u32;
    }
    if data.is_some_and(|d| slow_death(d).is_some()) {
        return DISABLED_MASK_ALL;
    }
    let held = 1 << DISABLED_HELD;
    if AI_UPDATE_MODULES.contains(&name) {
        return held;
    }
    match name {
        b"CountermeasuresBehavior"
        | b"AutoHealBehavior"
        | b"StealthUpdate"
        | b"StealthDetectorUpdate" => held,
        b"BaseRegenerateUpdate" => 1 << DISABLED_UNDERPOWERED,
        b"OCLUpdate"
        | b"PoisonedBehavior"
        | b"PropagandaTowerBehavior"
        | b"PhysicsBehavior"
        | b"RailroadBehavior" => DISABLED_MASK_ALL,
        b"ParticleUplinkCannonUpdate"
        | b"SpectreGunshipUpdate"
        | b"SpectreGunshipDeploymentUpdate" => {
            1 << DISABLED_SUBDUED
                | 1 << DISABLED_UNDERPOWERED
                | 1 << DISABLED_EMP
                | 1 << DISABLED_HACKED
        }
        _ => 0,
    }
}

/// A module's `update`, returning how long it sleeps.
fn update_module(
    list: &mut ObjectList,
    at: UpdateRef,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<u32> {
    let data = module_data(list, ctx, at.object, at.module);
    match module_name(list, ctx, at).as_str() {
        "AIUpdateInterface" => return ai::update(list, ctx, at.object, at.module),
        "PhysicsBehavior" => return physics::update(list, ctx, at.object, at.module),
        _ => {}
    }
    match data {
        // TechBuildingBehavior.cpp: the captured model condition follows
        // whether a playable side controls the building (a drawable
        // state); it then sleeps, pulsing its FX (a client effect) while
        // captured.
        Some(ModuleData::TechBuildingBehavior(d)) => {
            let player = controlling_player(list, ctx, at.object);
            let captured = ctx.players.players[player]
                .template
                .is_some_and(|t| ctx.player_templates.templates[t].playable_side);
            Ok(if d.pulse_fx.is_some() && d.pulse_fx_rate > 0 && captured {
                d.pulse_fx_rate
            } else {
                UPDATE_SLEEP_FOREVER
            })
        }
        // GenerateMinefieldBehavior.cpp: an upgradable field watches, every
        // frame once generated, for the object's EMP mine upgrade.
        Some(ModuleData::GenerateMinefieldBehavior(d)) => {
            let ModuleState::GenerateMinefield(state) =
                &list.objects[at.object].modules[at.module].state
            else {
                unreachable!("a GenerateMinefieldBehavior module");
            };
            if state.upgraded || !d.upgradable {
                return Ok(UPDATE_SLEEP_FOREVER);
            }
            if state.generated {
                let upgrade = ctx.upgrades.find(b"Upgrade_ChinaEMPMines", ctx.name_keys);
                if let Some(upgrade) = upgrade {
                    if list.objects[at.object].upgrades_completed & template_mask(upgrade) != 0 {
                        return Err(unsupported(
                            "replacing a minefield's mines with upgraded ones is not ported"
                                .to_owned(),
                        ));
                    }
                }
            }
            Ok(UPDATE_SLEEP_NONE)
        }
        _ => Err(unsupported(format!(
            "{}'s update is not ported",
            module_name(list, ctx, at)
        ))),
    }
}

/// The sleepy update loop of `GameLogic::update`: while the soonest
/// module's frame has come, it updates (unless its object is disabled in
/// a way it does not process, when it waits a frame), then sleeps from
/// now, in its own phase, and the heap rebalances.
pub fn update_sleepy_modules(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let now = ctx.frame;
    while let Some(&at) = list.sleepy_updates.heap.first() {
        let update = list.objects[at.object].modules[at.module]
            .update
            .expect("an update module");
        if update.next_call_frame() > now {
            break;
        }
        let disabled = list.objects[at.object].disabled_mask;
        let mut sleep = UPDATE_SLEEP_NONE;
        if disabled == 0 || disabled & disabled_types_to_process(list, ctx, at) != 0 {
            sleep = update_module(list, at, ctx)?.max(1);
        }
        let template = &ctx.things.templates[list.objects[at.object].template];
        let module = &mut list.objects[at.object].modules[at.module];
        let phase = module.update_phase(&template.behavior_modules);
        let update = module.update.as_mut().expect("an update module");
        update.set_next_call_frame(now.saturating_add(sleep), phase);
        list.sleepy_updates.rebalance(&mut list.objects, 0);
    }
    Ok(())
}

/// `Object::checkDisabledStatus` of each disabled object, in the object
/// list's order: a disabledness whose frame has come is cleared. Clearing
/// is not ported yet; nothing a new game disables ends.
pub fn check_disabled_status(list: &ObjectList, now: u32) -> io::Result<()> {
    for object in list.objects.iter() {
        for (i, &till) in object.disabled_till_frame.iter().enumerate() {
            if object.disabled_mask & 1 << i != 0 && now >= till {
                return Err(unsupported(
                    "ending a disabledness is not ported".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

/// The objects' part of one `GameLogic::update`: the sleepy updates, the
/// partition manager, the disabledness check, and the next frame. The
/// script engine, terrain, CRC, recorder, commands, AI, build assistant,
/// destroy list, weapon and locomotor stores and victory conditions that
/// run around them are not ported yet.
pub fn update_objects(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    update_sleepy_modules(list, ctx)?;
    partition::update(list, ctx)?;
    check_disabled_status(list, ctx.frame)?;
    ctx.frame += 1;
    Ok(())
}
