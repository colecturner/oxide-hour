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
use crate::production::{
    production_module, queue_create_unit, queue_upgrade, request_unique_unit_id,
};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{affected_by_upgrade, controlling_player, module_data, template_mask};
use crate::weapon::{set_weapon_lock, WeaponLock};
use iron_dunes_data::command::{CommandButton, COMMAND_OPTION_NAMES, GUI_COMMAND_NAMES};
use iron_dunes_data::module::{CommandButtonHuntUpdateModuleData, ModuleData};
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

/// `SpecialPowerStore::canUseSpecialPower`: the object must have a module
/// for the power, and its controlling player the power's required science.
fn can_use_special_power(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> bool {
    let has_module = (0..list.objects[object].modules.len()).any(|m| {
        module_data(list, ctx, object, m)
            .and_then(ModuleData::special_power_module)
            .is_some_and(|data| data.special_power.as_deref() == Some(power))
    });
    if !has_module {
        return false;
    }
    let Some(template) = ctx.special_powers.find(power) else {
        return false;
    };
    if template.required_science == iron_dunes_data::science::SCIENCE_INVALID {
        return true;
    }
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].has_science(template.required_science)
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
        "SPECIAL_POWER" if b.special_power.is_some() => {
            let power = b.special_power.as_deref().expect("a special power");
            // `Object::doCommandButton` forces the power only from a script;
            // anyone else must pass `SpecialPowerStore::canUseSpecialPower`.
            if source != CommandSource::Script && !can_use_special_power(list, ctx, object, power) {
                return Ok(());
            }
            crate::special_power::do_special_power_with_options(
                list, ctx, object, power, b.options,
            )?;
        }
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
                // `Object::doCommandButton` passes
                // `pu->requestUniqueUnitID()` as `queueCreateUnit`'s
                // argument, so the id is taken even when the queue refuses.
                let id = request_unique_unit_id(list, ctx, object);
                queue_create_unit(
                    list,
                    ctx,
                    object,
                    b.thing_template.expect("a button's thing"),
                    id,
                );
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
            let power = b.special_power.as_deref().expect("a special power");
            if source != CommandSource::Script && !can_use_special_power(list, ctx, object, power) {
                return Ok(());
            }
            crate::special_power::do_special_power_at_location(list, ctx, object, power, pos)?;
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
        ("COMBATDROP", Some(ai)) => {
            let pos = list.objects[target].position;
            crate::ai::combat_drop::ai_combat_drop(
                list,
                ctx,
                object,
                ai,
                Some(target),
                pos,
                source,
            )?;
        }
        ("SPECIAL_POWER", _) if b.special_power.is_some() => {
            let power = b.special_power.as_deref().expect("a special power");
            crate::special_power::do_special_power_at_object_with_options(
                list, ctx, object, power, target, b.options,
            )?;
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

/// `doTeamHuntWithCommandButton`'s test of the button: a special power that
/// targets an object, a weapon, or a way of entering.
fn can_hunt_with(ctx: &NewObjectContext<'_>, button: usize) -> bool {
    let b = &ctx.commands.buttons[button];
    match GUI_COMMAND_NAMES[b.command] {
        "SPECIAL_POWER" => {
            b.special_power.is_some()
                && (option(b, "NEED_TARGET_ENEMY_OBJECT")
                    || option(b, "NEED_TARGET_NEUTRAL_OBJECT")
                    || option(b, "NEED_TARGET_ALLY_OBJECT"))
        }
        "SWITCH_WEAPON" | "FIRE_WEAPON" | "HIJACK_VEHICLE" | "CONVERT_TO_CARBOMB"
        | "SABOTAGE_BUILDING" => true,
        _ => false,
    }
}

/// `doTeamHuntWithCommandButton`: each member with an AI, the button in its
/// command set and a `CommandButtonHuntUpdate` starts hunting with it.
pub fn team_hunt_with_command_button(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    button: usize,
) -> io::Result<()> {
    if !can_hunt_with(ctx, button) {
        return Ok(());
    }
    for member in ctx.teams.teams[team].members.clone() {
        if ai_module(list, member).is_none()
            || !command_buttons_of(list, ctx, member).contains(&button)
        {
            continue;
        }
        let hunt = (0..list.objects[member].modules.len()).find_map(|m| {
            match module_data(list, ctx, member, m) {
                Some(ModuleData::CommandButtonHuntUpdate(d)) => Some((m, d)),
                _ => None,
            }
        });
        if let Some((module, data)) = hunt {
            set_hunt_button(list, ctx, member, module, data, button)?;
        }
    }
    Ok(())
}

/// `CommandButtonHuntUpdate::setCommandButton`: if the object's command set
/// has the button, it stops what it is doing, updates at once and wakes.
fn set_hunt_button(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &CommandButtonHuntUpdateModuleData,
    button: usize,
) -> io::Result<()> {
    let found = command_buttons_of(list, ctx, object).contains(&button);
    let found = found.then_some(button);
    list.objects[object].modules[module].state = ModuleState::CommandButtonHunt { button: found };
    if found.is_none() || ai_module(list, object).is_none() {
        return Ok(());
    }
    crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
    hunt_update(list, ctx, object, module, data)?;
    crate::body::wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
    Ok(())
}

/// `CommandButtonHuntUpdate::update`: the hunt ends with an order from anyone
/// but the AI itself. A weapon hunts and stays locked; a special power or a
/// way of entering scans for a victim while idle, which is not ported.
pub(crate) fn hunt_update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &CommandButtonHuntUpdateModuleData,
) -> io::Result<u32> {
    let ModuleState::CommandButtonHunt { button } = list.objects[object].modules[module].state
    else {
        unreachable!("a command button hunt");
    };
    let (Some(ai), Some(button)) = (ai_module(list, object), button) else {
        return Ok(UPDATE_SLEEP_FOREVER);
    };
    let ModuleState::Ai(state) = &list.objects[object].modules[ai].state else {
        unreachable!("an AI module");
    };
    if state.last_command_source != CommandSource::Ai {
        list.objects[object].modules[module].state =
            ModuleState::CommandButtonHunt { button: None };
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let commands = ctx.commands;
    let b = &commands.buttons[button];
    match GUI_COMMAND_NAMES[b.command] {
        "SWITCH_WEAPON" | "FIRE_WEAPON" => {
            if crate::ai::deliver::is_idle_state(list, object, ai) {
                crate::ai::hunt::ai_hunt(list, ctx, object, ai, CommandSource::Ai)?;
            }
            // Just till the weapon is empty or the attack is done.
            crate::ai::attack::update_weapon_set(list, ctx, object);
            set_weapon_lock(
                &mut list.objects[object].weapon_set,
                b.weapon_slot as usize,
                WeaponLock::Temporarily,
            );
            Ok(UPDATE_SLEEP_NONE)
        }
        "SPECIAL_POWER" | "HIJACK_VEHICLE" | "CONVERT_TO_CARBOMB" | "SABOTAGE_BUILDING" => {
            if !crate::ai::deliver::is_idle_state(list, object, ai) {
                return Ok(data.scan_frames);
            }
            Err(not_ported(b, " scanning for a victim to hunt"))
        }
        _ => Ok(UPDATE_SLEEP_FOREVER),
    }
}
