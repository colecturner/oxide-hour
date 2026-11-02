// Based on EA's Object.cpp, ScriptActions.cpp, AIGroup.cpp and ControlBar.cpp;
// see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! What a script can do with a command button. A kind of button whose work
//! is not ported yet stops the map by name.

use crate::ai::moving::ai_enter;
use crate::contain::relationship;
use crate::module::{CommandSource, ModuleState};
use crate::object::{NewObjectContext, ObjectList};
use crate::player::Relationship;
use crate::production::{production_module, queue_upgrade};
use crate::upgrade::{affected_by_upgrade, template_mask};
use crate::weapon::{set_weapon_lock, WeaponLock};
use iron_dunes_data::command::{CommandButton, COMMAND_OPTION_NAMES, GUI_COMMAND_NAMES};
use iron_dunes_data::upgrade::UPGRADE_TYPE_OBJECT;
use std::io;

/// The bit of a button's option.
fn option(button: &CommandButton, name: &str) -> bool {
    let bit = COMMAND_OPTION_NAMES
        .iter()
        .position(|&o| o == name)
        .expect("a command option");
    button.options & (1 << bit) != 0
}

/// The buttons of the object's command set (`getCommandSetString`) as
/// `CommandSet::getCommandButton` gives them: a script's override, or the
/// set's.
pub(crate) fn command_buttons_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Vec<usize> {
    let o = &list.objects[object];
    let name = if o.command_set_override.is_empty() {
        &ctx.things.templates[o.template].command_set
    } else {
        &o.command_set_override
    };
    let Some(set) = ctx.commands.find_set(name) else {
        return Vec::new();
    };
    let overrides = &list.control_bar_overrides;
    ctx.commands.sets[set]
        .buttons
        .iter()
        .enumerate()
        .filter_map(|(slot, &b)| match overrides.get(&(name.clone(), slot)) {
            Some(&over) => over,
            None => b,
        })
        .collect()
}

/// `Object::canProduceUpgrade`: a button of its set makes it.
pub(crate) fn can_produce_upgrade(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    upgrade: usize,
) -> bool {
    let key = ctx.upgrades.templates[upgrade].name_key;
    command_buttons_of(list, ctx, object)
        .into_iter()
        .any(|b| ctx.commands.buttons[b].upgrade_template == Some(key))
}

/// The index of a button's upgrade, if it names one that exists.
fn button_upgrade(ctx: &NewObjectContext<'_>, button: &CommandButton) -> Option<usize> {
    let key = button.upgrade_template?;
    ctx.upgrades
        .templates
        .iter()
        .rposition(|u| u.name_key == key)
}

fn not_ported(button: &CommandButton, at: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "command button {}{at} is not ported",
            GUI_COMMAND_NAMES[button.command]
        ),
    )
}

fn ai_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
}

/// `Object::doCommandButton`: nothing from a disabled object, or for a
/// button it has no means to carry out.
pub fn do_command_button(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    button: usize,
    source: CommandSource,
) -> io::Result<()> {
    if list.objects[object].disabled_mask != 0 {
        return Ok(());
    }
    let commands = ctx.commands;
    let b = &commands.buttons[button];
    match GUI_COMMAND_NAMES[b.command] {
        "STOP" if ai_module(list, object).is_some() => {
            crate::ai_player::ai_idle_from(list, ctx, object, source)?;
        }
        "SWITCH_WEAPON" => {
            crate::ai::attack::update_weapon_set(list, ctx, object);
            set_weapon_lock(
                &mut list.objects[object].weapon_set,
                b.weapon_slot as usize,
                WeaponLock::Permanently,
            );
        }
        "OBJECT_UPGRADE" | "PLAYER_UPGRADE" => {
            let Some(upgrade) = button_upgrade(ctx, b) else {
                return Ok(());
            };
            let template = &ctx.upgrades.templates[upgrade];
            if template.upgrade_type == UPGRADE_TYPE_OBJECT {
                let mask = template_mask(template);
                if list.objects[object].upgrades_completed & mask == mask
                    || !affected_by_upgrade(list, ctx, object, upgrade)?
                {
                    return Ok(());
                }
            }
            if production_module(list, ctx, object).is_some() {
                queue_upgrade(list, ctx, object, upgrade)?;
            }
        }
        "SPECIAL_POWER" if b.special_power.is_some() => return Err(not_ported(b, "")),
        "FIRE_WEAPON" if ai_module(list, object).is_some() => {
            if !option(b, "NEED_TARGET_ENEMY_OBJECT")
                && !option(b, "NEED_TARGET_NEUTRAL_OBJECT")
                && !option(b, "NEED_TARGET_ALLY_OBJECT")
                && !option(b, "NEED_TARGET_POS")
            {
                return Err(not_ported(b, ""));
            }
        }
        "UNIT_BUILD" | "DOZER_CONSTRUCT" if b.thing_template.is_some() => {
            if production_module(list, ctx, object).is_some() {
                return Err(not_ported(b, ""));
            }
        }
        "HACK_INTERNET" if ai_module(list, object).is_some() => return Err(not_ported(b, "")),
        "SELL" => return Err(not_ported(b, "")),
        _ => {}
    }
    Ok(())
}

/// `Object::doCommandButtonAtPosition`.
pub fn do_command_button_at_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    button: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    if list.objects[object].disabled_mask != 0 {
        return Ok(());
    }
    let commands = ctx.commands;
    let b = &commands.buttons[button];
    let ai = ai_module(list, object);
    match (GUI_COMMAND_NAMES[b.command], ai) {
        ("SPECIAL_POWER", _) if b.special_power.is_some() => {
            return Err(not_ported(b, " at a position"))
        }
        ("ATTACK_MOVE", Some(ai)) => {
            crate::ai::moving::ai_attack_move_to_position(list, ctx, object, ai, pos, source)?;
        }
        ("STOP", Some(_)) => crate::ai_player::ai_idle_from(list, ctx, object, source)?,
        ("DOZER_CONSTRUCT", _) => return Err(not_ported(b, " at a position")),
        ("FIRE_WEAPON", Some(_)) if option(b, "NEED_TARGET_POS") => {
            return Err(not_ported(b, " at a position"))
        }
        _ => {}
    }
    Ok(())
}

/// `CommandButton::isValidToUseOn` with no target, by script: for an
/// upgrade, an object with a queue with no upgrade in it, that the upgrade
/// would change and that does not have it. Whether a special power could be
/// used stops the map by name; a button with neither cannot be.
pub(crate) fn is_valid_to_use(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    button: usize,
) -> io::Result<bool> {
    let commands = ctx.commands;
    let b = &commands.buttons[button];
    if let Some(upgrade) = button_upgrade(ctx, b) {
        let Some(queue) = crate::production::production(list, ctx, object) else {
            return Ok(false);
        };
        if queue.queue.iter().any(|entry| entry.upgrade.is_some()) {
            return Ok(false);
        }
        let mask = template_mask(&ctx.upgrades.templates[upgrade]);
        return Ok(affected_by_upgrade(list, ctx, object, upgrade)?
            && list.objects[object].upgrades_completed & mask != mask);
    }
    let need_object = option(b, "NEED_TARGET_ENEMY_OBJECT")
        || option(b, "NEED_TARGET_NEUTRAL_OBJECT")
        || option(b, "NEED_TARGET_ALLY_OBJECT");
    if need_object || option(b, "NEED_TARGET_POS") || b.special_power.is_none() {
        return Ok(false);
    }
    Err(not_ported(b, " tested as valid to use"))
}

/// `Object::doCommandButtonAtObject`.
pub fn do_command_button_at_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    button: usize,
    target: usize,
    source: CommandSource,
) -> io::Result<()> {
    if list.objects[object].disabled_mask != 0 {
        return Ok(());
    }
    let commands = ctx.commands;
    let b = &commands.buttons[button];
    let ai = ai_module(list, object);
    match (GUI_COMMAND_NAMES[b.command], ai) {
        ("COMBATDROP", Some(_)) => return Err(not_ported(b, " at an object")),
        ("SPECIAL_POWER", _) if b.special_power.is_some() => {
            return Err(not_ported(b, " at an object"))
        }
        ("STOP", Some(_)) => crate::ai_player::ai_idle_from(list, ctx, object, source)?,
        ("FIRE_WEAPON", Some(ai)) => {
            // COMMAND_OPTION_NEED_OBJECT_TARGET.
            let enemy = option(b, "NEED_TARGET_ENEMY_OBJECT");
            let neutral = option(b, "NEED_TARGET_NEUTRAL_OBJECT");
            let ally = option(b, "NEED_TARGET_ALLY_OBJECT");
            if !(enemy || neutral || ally) {
                return Ok(());
            }
            // CommandButton::isValidObjectTarget.
            let valid = match relationship(list, ctx, object, target) {
                Relationship::Enemies => enemy,
                Relationship::Neutral => neutral,
                Relationship::Allies => ally,
            };
            if !valid {
                return Ok(());
            }
            if option(b, "ATTACK_OBJECTS_POSITION") {
                return Err(not_ported(b, " at an object's position"));
            }
            crate::ai::attack::update_weapon_set(list, ctx, object);
            set_weapon_lock(
                &mut list.objects[object].weapon_set,
                b.weapon_slot as usize,
                WeaponLock::Temporarily,
            );
            crate::ai::attack::ai_attack_object_with_max_shots(
                list,
                ctx,
                object,
                ai,
                target,
                b.max_shots_to_fire,
                source,
            )?;
        }
        ("HIJACK_VEHICLE" | "CONVERT_TO_CARBOMB" | "SABOTAGE_BUILDING", Some(ai)) => {
            ai_enter(list, ctx, object, ai, target, source)?;
        }
        _ => {}
    }
    Ok(())
}
