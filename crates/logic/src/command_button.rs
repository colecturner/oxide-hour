// Based on EA's Object.cpp, ScriptActions.cpp, AIGroup.cpp and ControlBar.cpp;
// see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! What a script can do with a command button. A kind of button whose work
//! is not ported yet stops the map by name.

use crate::ai::moving::ai_enter;
use crate::collide::would_like_to_collide_with;
use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::module::{CommandSource, ModuleState};
use crate::object::{NewObjectContext, ObjectList};
use crate::partition::{
    boundary_distance_2d, objects_near_to_far_by_center, relationship_to_default_team,
};
use crate::player::Relationship;
use crate::production::{
    production_module, queue_create_unit, queue_upgrade, request_unique_unit_id,
};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{affected_by_upgrade, controlling_player, module_data, template_mask};
use crate::weapon::{set_weapon_lock, WeaponLock};
use iron_dunes_data::command::{CommandButton, COMMAND_OPTION_NAMES, GUI_COMMAND_NAMES};
use iron_dunes_data::module::{CommandButtonHuntUpdateModuleData, ModuleData};
use iron_dunes_data::special_power::SPECIAL_POWER_NAMES;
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

/// `Object::getSpecialPowerModule`: the object has a module for the power.
fn has_special_power_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> bool {
    (0..list.objects[object].modules.len()).any(|m| {
        module_data(list, ctx, object, m)
            .and_then(ModuleData::special_power_module)
            .is_some_and(|data| data.special_power.as_deref() == Some(power))
    })
}

/// `SpecialPowerStore::canUseSpecialPower`: the object must have a module
/// for the power, and its controlling player the power's required science.
fn can_use_special_power(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> bool {
    if !has_special_power_module(list, ctx, object, power) {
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

/// `ActionManager::canDoSpecialPower` with `checkSourceRequirements` false,
/// as `CommandButton::isValidToUseOn` calls it: a module for the power and
/// one of the power kinds that needs no target. Readiness and the required
/// science are execution checks, not validity checks.
fn can_do_special_power(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> bool {
    if !has_special_power_module(list, ctx, object, power) {
        return false;
    }
    let Some(template) = ctx.special_powers.find(power) else {
        return false;
    };
    matches!(
        SPECIAL_POWER_NAMES.get(template.power_type).copied(),
        Some(
            "SPECIAL_REMOTE_CHARGES"
                | "SPECIAL_CIA_INTELLIGENCE"
                | "SPECIAL_COMMUNICATIONS_DOWNLOAD"
                | "SPECIAL_DETONATE_DIRTY_NUKE"
                | "SPECIAL_CHANGE_BATTLE_PLANS"
                | "SPECIAL_LAUNCH_BAIKONUR_ROCKET"
        )
    )
}

fn ai_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
}

/// `privateHackInternet`'s `findUpdateModule(NAMEKEY("HackInternetAIUpdate"))`:
/// whether the object has the update whose UNPACKING state a hack begins.
/// It is a separate behavior from the AI module, so a hack button on any other
/// unit has no module to start.
fn has_hack_internet_module(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    (0..list.objects[object].modules.len()).any(|m| {
        matches!(
            module_data(list, ctx, object, m),
            Some(ModuleData::HackInternetAiUpdate(_))
        )
    })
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
            let ai = ai_module(list, object).expect("an AI module");
            if !option(b, "NEED_TARGET_ENEMY_OBJECT")
                && !option(b, "NEED_TARGET_NEUTRAL_OBJECT")
                && !option(b, "NEED_TARGET_ALLY_OBJECT")
                && !option(b, "NEED_TARGET_POS")
            {
                // `TheSuperHackers @bugfix Caball009 09/08/2025`: the
                // original's null position would crash; the position is
                // irrelevant to the attack, so use the object's own.
                crate::ai::attack::update_weapon_set(list, ctx, object);
                set_weapon_lock(
                    &mut list.objects[object].weapon_set,
                    b.weapon_slot as usize,
                    WeaponLock::Temporarily,
                );
                let position = list.objects[object].position;
                crate::ai::chase::ai_attack_position(
                    list,
                    ctx,
                    object,
                    ai,
                    position,
                    b.max_shots_to_fire,
                    source,
                )?;
            }
            // A button that needs an object or a position cannot fire
            // without one: the original only debug-crashes and skips.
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
        "HACK_INTERNET" if ai_module(list, object).is_some() => {
            // `AIUpdateInterface::privateHackInternet` runs through
            // `aiDoCommand`, which checks `isAllowedToRespondToAiCommands`
            // before it clears anything: a dead or sleeping unit, or a
            // player's command to a `ForbidPlayerCommands` module, ignores
            // the button.
            let ai = ai_module(list, object).expect("an AI module");
            if !crate::ai::combat_drop::allowed_to_respond_to_ai_commands(
                list, ctx, object, ai, source,
            ) {
                return Ok(());
            }
            // `privateHackInternet` clears the machine, records the source,
            // and then asks the object's `HackInternetAIUpdate` to start.
            // `ai_hack_internet` runs the UNPACKING, HACK_INTERNET and
            // PACKING states; a unit without the module has nothing to start
            // and only keeps the cleared machine. The original's `clear()`
            // calls the state's `onExit` but not `AIIdleState::onEnter`, so
            // this path must not start idle behaviour or draw its random
            // sleep offset.
            if has_hack_internet_module(list, ctx, object) {
                return crate::ai::hack::ai_hack_internet(list, ctx, object, ai, source);
            }
            crate::ai::moving::exit_state_to_clear(list, ctx, object, ai)?;
            let ModuleState::Ai(state) = &mut list.objects[object].modules[ai].state else {
                unreachable!("an AI module")
            };
            state.last_command_source = source;
            crate::ai::moving::wake_up_now(list, ctx, object, ai);
        }
        "SELL" => crate::sell::sell_object(list, ctx, object)?,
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
            crate::ai::moving::ai_attack_move_to_position_limited(
                list,
                ctx,
                object,
                ai,
                pos,
                b.max_shots_to_fire,
                source,
            )?;
        }
        ("STOP", Some(_)) => crate::ai_player::ai_idle_from(list, ctx, object, source)?,
        ("DOZER_CONSTRUCT", _) => {
            // `getThingTemplate()` may be null; `buildObjectNow` does nothing.
            let Some(plan) = b.thing_template else {
                return Ok(());
            };
            let player = controlling_player(list, ctx, object);
            // `BuildAssistant::buildObjectNow` validates the constructor's
            // command set, then either gives a dozer its construct task or
            // instantiates the thing. It never clears a new structure's
            // under-construction status: only the dozer finishing it or a
            // matching AI build-list entry does that.
            let _ = crate::ai_player::build_object_now_with_constructor(
                list,
                ctx,
                Some(object),
                player,
                plan,
                pos,
                0.0,
            )?;
        }
        ("FIRE_WEAPON", Some(ai)) if option(b, "NEED_TARGET_POS") => {
            // The original's constructor has loaded the weapon set by now;
            // this port loads it lazily, so make the slot the lock names
            // exist before taking it.
            crate::ai::attack::update_weapon_set(list, ctx, object);
            set_weapon_lock(
                &mut list.objects[object].weapon_set,
                b.weapon_slot as usize,
                WeaponLock::Temporarily,
            );
            crate::ai::chase::ai_attack_position(
                list,
                ctx,
                object,
                ai,
                pos,
                b.max_shots_to_fire,
                source,
            )?;
        }
        _ => {}
    }
    Ok(())
}

/// `CommandButton::isValidToUseOn` with no target, by script: for an
/// upgrade, an object with an empty production queue, that the upgrade
/// would change and that does not have it. The source refuses an object
/// whose queue holds an entry with `getProductionUpgrade() != NULL`, but
/// `ProductionEntry` keeps `m_objectToProduce` and `m_upgradeToResearch`
/// in one union, so a unit in production fails the test as well
/// (retail 1.04 tests the shared slot at entry+8, rng build 0x54085b). A
/// button that needs a target
/// cannot be used without one; otherwise `ActionManager::canDoSpecialPower`
/// must accept its special power, and a button with no power cannot be used.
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
        if !queue.queue.is_empty() {
            return Ok(false);
        }
        let mask = template_mask(&ctx.upgrades.templates[upgrade]);
        return Ok(affected_by_upgrade(list, ctx, object, upgrade)?
            && list.objects[object].upgrades_completed & mask != mask);
    }
    let need_object = option(b, "NEED_TARGET_ENEMY_OBJECT")
        || option(b, "NEED_TARGET_NEUTRAL_OBJECT")
        || option(b, "NEED_TARGET_ALLY_OBJECT");
    if need_object || option(b, "NEED_TARGET_POS") {
        return Ok(false);
    }
    let Some(power) = b.special_power.as_deref() else {
        return Ok(false);
    };
    Ok(can_do_special_power(list, ctx, object, power))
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
            crate::ai::attack::update_weapon_set(list, ctx, object);
            set_weapon_lock(
                &mut list.objects[object].weapon_set,
                b.weapon_slot as usize,
                WeaponLock::Temporarily,
            );
            if option(b, "ATTACK_OBJECTS_POSITION") {
                // The object only supplies a place: attack there, with no
                // victim kept.
                let position = list.objects[target].position;
                crate::ai::chase::ai_attack_position(
                    list,
                    ctx,
                    object,
                    ai,
                    position,
                    b.max_shots_to_fire,
                    source,
                )?;
            } else {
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
/// way of entering waits while busy and otherwise scans for a victim.
pub fn hunt_update(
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
            if ai_is_idle(list, object, ai) {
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
        "SPECIAL_POWER" => {
            if !ai_is_idle(list, object, ai) {
                return Ok(data.scan_frames);
            }
            // `findSpecialAbilityUpdate`: a power with no `SpecialAbilityUpdate`
            // (an OCL power, for one, which is not an ability) is never
            // hunted. One whose ability is running is not used again until it
            // stops.
            if let Some(power) = b.special_power.as_deref() {
                let Some((ability, _)) =
                    crate::special_ability::module_for_power(list, ctx, object, power)
                else {
                    return Ok(UPDATE_SLEEP_FOREVER);
                };
                if matches!(
                    &list.objects[object].modules[ability].state,
                    ModuleState::SpecialAbility(s) if s.active
                ) {
                    return Ok(data.scan_frames);
                }
            }
            if let Some(victim) = scan_closest_target(list, ctx, object, button, data)? {
                do_command_button_at_object(list, ctx, object, button, victim, CommandSource::Ai)?;
            }
            Ok(data.scan_frames)
        }
        "HIJACK_VEHICLE" | "CONVERT_TO_CARBOMB" | "SABOTAGE_BUILDING" => {
            if !ai_is_idle(list, object, ai) {
                return Ok(data.scan_frames);
            }
            if let Some(victim) = scan_closest_target(list, ctx, object, button, data)? {
                do_command_button_at_object(list, ctx, object, button, victim, CommandSource::Ai)?;
            }
            Ok(data.scan_frames)
        }
        _ => Ok(UPDATE_SLEEP_FOREVER),
    }
}

/// `AIUpdateInterface::isIdle`, which the hunts call: the machine's
/// current state is `AI_IDLE` (`reference/community-AIUpdate.cpp:3124-3132`).
/// `getCurrentStateID` and `isInIdleState` read `m_currentState` only, so
/// a temporary state such as a move out of the way running over the idle
/// state leaves the unit idle (`AIStateMachine.h:161`,
/// `reference/community-StateMachine.h:255-256`).
fn ai_is_idle(list: &ObjectList, object: usize, ai: usize) -> bool {
    match &list.objects[object].modules[ai].state {
        ModuleState::Ai(state) => state.is_idle(),
        _ => unreachable!("an AI module"),
    }
}

/// `OBJECT_STATUS_STEALTHED`.
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;

/// The modules whose `isSabotageBuildingCrateCollide` is true.
const SABOTAGE_MODULES: [&[u8]; 8] = [
    b"SabotageCommandCenterCrateCollide",
    b"SabotageFakeBuildingCrateCollide",
    b"SabotageInternetCenterCrateCollide",
    b"SabotageMilitaryFactoryCrateCollide",
    b"SabotagePowerPlantCrateCollide",
    b"SabotageSuperweaponCrateCollide",
    b"SabotageSupplyCenterCrateCollide",
    b"SabotageSupplyDropzoneCrateCollide",
];

/// Whether the template has the named behavior module.
fn has_behavior(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, name: &[u8]) -> bool {
    ctx.things.templates[list.objects[object].template]
        .behavior_modules
        .iter()
        .any(|module| module.name == name)
}

/// `PartitionFilterStealthedAndUndetected(me, FALSE)`: a stealthed,
/// undetected object is rejected unless it is a disguiser, as is a
/// container of an enemy's whose occupants are all stealthed and
/// undetected. A disguised one is hidden unless its look is an enemy's.
/// A container is hidden through its *apparent* controller: only a
/// garrison overrides `OpenContain`'s null, so a transport, overlord, cave
/// or parachute full of hidden riders stays visible.
fn hidden_by_stealth(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    other: usize,
) -> bool {
    let o = &list.objects[other];
    if o.status & OBJECT_STATUS_STEALTHED != 0
        && o.status & crate::death::status_bit("DETECTED") == 0
    {
        if !is_kind_of(&ctx.things.templates[o.template], "DISGUISER") {
            return true;
        }
        if o.status & crate::death::status_bit("DISGUISED") != 0 {
            return !disguised_player_is_enemy(list, ctx, me, other);
        }
        return false;
    }
    let Some(state) = garrison_state(list, other) else {
        return false;
    };
    let contain = &state.contain;
    if contain.stealth_units_contained != contain.contained.len() as i32 {
        return false;
    }
    let Some(&first) = contain.contained.first() else {
        return false;
    };
    // One detected rider is enough to expose the whole garrison.
    if list.objects[first].status & crate::death::status_bit("DETECTED") != 0 {
        return false;
    }
    let observer = controlling_player(list, ctx, me);
    let Some(apparent) = apparent_controlling_player(list, ctx, other, observer) else {
        return false;
    };
    team_relationship_to_default_team(ctx, list.objects[me].team, apparent) == Relationship::Enemies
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
/// neutral.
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

/// `Team::getRelationship` toward the default team of a player: the team's
/// overrides toward that team and its player, then its controlling player's
/// overrides toward the team, before that player's view of the other.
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

/// `GarrisonContain::getApparentControllingPlayer`: a garrison whose riders
/// are all stealthed (the `STEALTH_GARRISON` kind, as
/// `getStealthUnitsContained` counts them) with the first undetected hides
/// its current controller from players it is not allied with and shows the
/// team it had before its first rider instead. `OpenContain`, every other
/// container, returns null.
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
        && state.contain.contained.first().is_some_and(|&first| {
            list.objects[first].status & crate::death::status_bit("DETECTED") == 0
        });
    if hidden
        && player_relationship_to_default_team(ctx, current, observing) != Relationship::Allies
    {
        if let Some(original_team) = state.original_team {
            return team_controlling_player(ctx, original_team);
        }
    }
    Some(current)
}

/// `PartitionFilterStealthedAndUndetected::allow`'s disguised branch: a
/// stealthed, undetected `DISGUISER` is visible when its disguise's
/// controlling player's default team is the source's enemy. An object with
/// no `StealthUpdate`, one with no template to look like (`isDisguised`), or
/// a disguise index no player has counts as visible.
fn disguised_player_is_enemy(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    victim: usize,
) -> bool {
    let Some((template, index)) = list.objects[victim]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Stealth {
                disguise_as_template,
                disguise_as_player_index,
                ..
            } => Some((disguise_as_template, disguise_as_player_index)),
            _ => None,
        })
    else {
        return true;
    };
    // `isDisguised`: it has a template to look like.
    if template.is_none() {
        return true;
    }
    let Ok(index) = usize::try_from(index) else {
        return true;
    };
    if index >= ctx.players.players.len() {
        return true;
    }
    let source_player = controlling_player(list, ctx, source);
    relationship_to_default_team(ctx, source_player, index) == Relationship::Enemies
}

/// The alive, same-map, stealth and relationship filters
/// `CommandButtonHuntUpdate::scanClosestTarget` builds.
fn scan_allows(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    other: usize,
    relationship_filter: Option<Relationship>,
) -> bool {
    let o = &list.objects[other];
    if o.effectively_dead || o.off_map != list.objects[me].off_map {
        return false;
    }
    if hidden_by_stealth(list, ctx, me, other) {
        return false;
    }
    relationship_filter.is_none_or(|wanted| relationship(list, ctx, me, other) == wanted)
}

/// `ActionManager::canHijackVehicle`, asked by the hunt as the AI: a live
/// enemy vehicle, not fogged for a human's hunter
/// (`isObjectShroudedForAction`), that is not an aircraft or drone, and a
/// hijack crate the object would like to use on it.
pub(crate) fn can_hijack_vehicle(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> bool {
    let them = &list.objects[other];
    if them.effectively_dead
        || relationship(list, ctx, object, other) != Relationship::Enemies
        || shrouded_for_action(list, ctx, object, other, CommandSource::Ai)
    {
        return false;
    }
    let thing = &ctx.things.templates[them.template];
    if !is_kind_of(thing, "VEHICLE") || is_kind_of(thing, "AIRCRAFT") || is_kind_of(thing, "DRONE")
    {
        return false;
    }
    has_behavior(list, ctx, object, b"ConvertToHijackedVehicleCrateCollide")
        && would_like_to_collide_with(list, ctx, object, other)
}

/// `ActionManager::canConvertObjectToCarBomb`, asked by the hunt as the
/// AI: a live object, not fogged for a human's hunter
/// (`isObjectShroudedForAction`), with a `ConvertToCarBombCrateCollide`
/// module that would like to collide with it. The partition's relationship
/// filter allows only neutrals.
pub(crate) fn can_convert_to_carbomb(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> bool {
    if list.objects[other].effectively_dead
        || shrouded_for_action(list, ctx, object, other, CommandSource::Ai)
    {
        return false;
    }
    has_behavior(list, ctx, object, b"ConvertToCarBombCrateCollide")
        && would_like_to_collide_with(list, ctx, object, other)
}

/// `ActionManager::canSabotageBuilding`, asked by the hunt as the AI: a
/// live enemy object, not fogged for a human's hunter
/// (`isObjectShroudedForAction`), with a sabotage crate module that would
/// like to collide with it.
pub(crate) fn can_sabotage_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> bool {
    let them = &list.objects[other];
    if them.effectively_dead
        || relationship(list, ctx, object, other) != Relationship::Enemies
        || shrouded_for_action(list, ctx, object, other, CommandSource::Ai)
    {
        return false;
    }
    SABOTAGE_MODULES
        .iter()
        .any(|&name| has_behavior(list, ctx, object, name))
        && would_like_to_collide_with(list, ctx, object, other)
}

/// `CommandButtonHuntUpdate::scanClosestTarget`'s enter half: of the live,
/// same-map, visible objects of the button's relationship, the nearest the
/// enter predicate accepts.
fn scan_enter_target(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    button: usize,
    data: &CommandButtonHuntUpdateModuleData,
) -> io::Result<Option<usize>> {
    let command = GUI_COMMAND_NAMES[ctx.commands.buttons[button].command];
    let relationship_filter = match command {
        "CONVERT_TO_CARBOMB" => Some(Relationship::Neutral),
        _ => Some(Relationship::Enemies),
    };
    let accepts = |other: usize| match command {
        "HIJACK_VEHICLE" => can_hijack_vehicle(list, ctx, object, other),
        "CONVERT_TO_CARBOMB" => can_convert_to_carbomb(list, ctx, object, other),
        "SABOTAGE_BUILDING" => can_sabotage_building(list, ctx, object, other),
        _ => false,
    };
    let pos = list.objects[object].position;
    let targets = objects_near_to_far_by_center(list, pos, data.scan_range, |other| {
        Ok(scan_allows(list, ctx, object, other, relationship_filter) && accepts(other))
    })?;
    Ok(targets.first().copied())
}

/// `CommandButtonHuntUpdate::scanClosestTarget`'s special-power half: the
/// best live, same-map, visible enemy the object has a module for, using
/// the attack priority set when there is one and the range otherwise. A
/// building capture ignores the relationship filter and skips the object's
/// own and allied buildings, and a Black Lotus vehicle hack skips disabled
/// vehicles because the hack would do nothing to them again.
///
/// The original also accepts a candidate only if
/// `ActionManager::canDoSpecialPowerAtObject` allows it: the module's
/// readiness, whether the target is shrouded, and the power's own target
/// rules (`canCaptureBuilding`, `canDisableVehicleViaHacking` and the rest).
/// This scan keeps `can_use_special_power`'s module and science checks and
/// the module readiness the original checks with `getPercentReady() >= 1`;
/// the shrouding and per-power target predicates are not ported yet.
fn scan_special_power_target(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    button: usize,
    data: &CommandButtonHuntUpdateModuleData,
) -> io::Result<Option<usize>> {
    let Some(power) = ctx.commands.buttons[button].special_power.clone() else {
        return Ok(None);
    };
    if !can_use_special_power(list, ctx, object, &power) {
        return Ok(None);
    }
    if !crate::special_power::module_fully_ready(list, ctx, object, &power)? {
        return Ok(None);
    }
    let kind = ctx
        .special_powers
        .find(&power)
        .and_then(|template| SPECIAL_POWER_NAMES.get(template.power_type).copied())
        .unwrap_or("SPECIAL_INVALID");
    let capture = kind == "SPECIAL_INFANTRY_CAPTURE_BUILDING";
    let black_lotus = kind == "SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK";
    let relationship_filter = (!capture).then_some(Relationship::Enemies);
    let info = ai_module(list, object)
        .and_then(|ai| match &list.objects[object].modules[ai].state {
            ModuleState::Ai(state) => state.attack_info,
            _ => None,
        })
        .and_then(|info| list.scripts.as_ref()?.attack_infos.get(info));
    let pos = list.objects[object].position;
    let targets = objects_near_to_far_by_center(list, pos, data.scan_range, |other| {
        Ok(scan_allows(list, ctx, object, other, relationship_filter))
    })?;
    let (mut effective, mut actual) = (0, 0);
    let mut best = None;
    for other in targets {
        if black_lotus && list.objects[other].disabled_mask != 0 {
            continue;
        }
        if capture {
            if controlling_player(list, ctx, other) == controlling_player(list, ctx, object) {
                continue;
            }
            if relationship(list, ctx, object, other) == Relationship::Allies {
                continue;
            }
        }
        if !can_do_special_power_at_object(list, ctx, object, other, kind) {
            continue;
        }
        let (_, dist_sqr) = boundary_distance_2d(list, object, other, f32::MAX);
        let dist = dist_sqr.sqrt();
        let mut priority = (data.scan_range - dist) as i32;
        if let Some(info) = info {
            priority = info.priority(list.objects[other].template);
        }
        if priority == 0 {
            continue; // do not attack zero priority targets.
        }
        let modifier = (dist / ctx.ai_data.attack_priority_distance_modifier) as i32;
        let modified = (priority - modifier).max(1);
        if modified > effective || (modified == effective && priority > actual) {
            effective = modified;
            actual = priority;
            best = Some(other);
        }
    }
    Ok(best)
}

/// `ActionManager::isObjectShroudedForAction`: a human player's object,
/// asked by anything but a script, cannot act on a target fogged or worse
/// for it.
fn shrouded_for_action(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    target: usize,
    source: CommandSource,
) -> bool {
    let player = controlling_player(list, ctx, me);
    ctx.players.players[player].player_type == crate::player::PlayerType::Human
        && source != CommandSource::Script
        && crate::partition::is_fogged_for(list, ctx, me, target)
}

/// `appearsToContainFriendlies`: a container whose apparent controller the
/// object's team does not consider an enemy. Only a garrison has an
/// apparent controller.
pub(crate) fn appears_to_contain_friendlies(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    other: usize,
) -> bool {
    let observer = controlling_player(list, ctx, me);
    apparent_controlling_player(list, ctx, other, observer).is_some_and(|apparent| {
        team_relationship_to_default_team(ctx, list.objects[me].team, apparent)
            != Relationship::Enemies
    })
}

/// Stealthed and neither detected nor disguised.
pub(crate) fn hidden_for_special_power(list: &ObjectList, other: usize) -> bool {
    let status = list.objects[other].status;
    status & OBJECT_STATUS_STEALTHED != 0
        && status & crate::death::status_bit("DETECTED") == 0
        && status & crate::death::status_bit("DISGUISED") == 0
}

/// `ActionManager::canCaptureBuilding` past the source checks the hunt has
/// already made (the power's module, fully ready): a live structure not
/// immune to capture, built and not sold, not shrouded for the action, an
/// enemy's or capturable and not an ally's, not hidden by stealth, with no
/// visible garrison riders and not appearing to hold friendlies.
pub(crate) fn can_capture_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    other: usize,
    source: CommandSource,
) -> bool {
    let thing = &ctx.things.templates[list.objects[other].template];
    if is_kind_of(thing, "IMMUNE_TO_CAPTURE") || list.objects[other].effectively_dead {
        return false;
    }
    if !is_kind_of(thing, "STRUCTURE") {
        return false;
    }
    let status = list.objects[other].status;
    if status & (crate::death::status_bit("UNDER_CONSTRUCTION") | crate::death::status_bit("SOLD"))
        != 0
    {
        return false;
    }
    if shrouded_for_action(list, ctx, me, other, source) {
        return false;
    }
    let r = relationship(list, ctx, me, other);
    if !(r == Relationship::Enemies
        || (is_kind_of(thing, "CAPTURABLE") && r != Relationship::Allies))
    {
        return false;
    }
    if hidden_for_special_power(list, other) {
        return false;
    }
    if crate::partition::is_garrisonable(list, ctx, other) {
        if let Some(state) = garrison_state(list, other) {
            let contain = &state.contain;
            if contain.contained.len() as i32 - contain.stealth_units_contained > 0 {
                return false;
            }
        }
    }
    !appears_to_contain_friendlies(list, ctx, me, other)
}

/// `SpecialAbilityUpdate::findSpecialObjectWithProducerID`: whether one of
/// the ability's live special objects was produced by (stuck to) the
/// target.
fn has_special_object_on(
    list: &ObjectList,
    ability: &crate::special_ability::SpecialAbility,
    target: usize,
) -> bool {
    let id = list.objects[target].id;
    ability
        .special_object_ids
        .iter()
        .filter_map(|&special| list.find(special))
        .any(|special| list.objects[special].producer == id)
}

/// `Object::findSpecialAbilityUpdate`: the object's `SpecialAbilityUpdate`
/// state for the power type, if it has one.
fn special_ability_for_type<'a>(
    list: &'a ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    kind: &str,
) -> Option<(
    &'a crate::special_ability::SpecialAbility,
    &'a iron_dunes_data::module::SpecialAbilityUpdateModuleData,
)> {
    (0..list.objects[object].modules.len()).find_map(|m| {
        let Some(ModuleData::SpecialAbilityUpdate(d)) = module_data(list, ctx, object, m) else {
            return None;
        };
        let power = ctx.special_powers.find(d.special_power.as_deref()?)?;
        if SPECIAL_POWER_NAMES.get(power.power_type).copied() != Some(kind) {
            return None;
        }
        match &list.objects[object].modules[m].state {
            ModuleState::SpecialAbility(s) => Some((&**s, d)),
            _ => None,
        }
    })
}

/// `ActionManager::canDoSpecialPowerAtObject(me, other, CMD_FROM_AI,
/// spTemplate, 0)` as the hunt asks it, past the source checks the hunt
/// has made already (the power's module, fully ready). Location powers,
/// and every kind the switch does not name, are never done at an object.
pub(crate) fn can_do_special_power_at_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    me: usize,
    other: usize,
    kind: &str,
) -> bool {
    let source = CommandSource::Ai;
    let o = &list.objects[other];
    if o.effectively_dead || shrouded_for_action(list, ctx, me, other, source) {
        return false;
    }
    let thing = &ctx.things.templates[o.template];
    let kind_of = |name| is_kind_of(thing, name);
    let r = relationship(list, ctx, me, other);
    match kind {
        "SPECIAL_BATTLESHIP_BOMBARDMENT" => r != Relationship::Allies,
        "SPECIAL_TANKHUNTER_TNT_ATTACK" => {
            kind_of("STRUCTURE") || (kind_of("VEHICLE") && !kind_of("AIRCRAFT"))
        }
        "SPECIAL_BOOBY_TRAP" => {
            kind_of("STRUCTURE") && matches!(r, Relationship::Neutral | Relationship::Allies)
        }
        "SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES" => {
            kind_of("VEHICLE") && r == Relationship::Enemies
        }
        "SPECIAL_HACKER_DISABLE_BUILDING" => {
            kind_of("STRUCTURE")
                && r == Relationship::Enemies
                && kind_of("CAPTURABLE")
                && !kind_of("REBUILD_HOLE")
        }
        "SPECIAL_INFANTRY_CAPTURE_BUILDING" | "SPECIAL_BLACKLOTUS_CAPTURE_BUILDING" => {
            can_capture_building(list, ctx, me, other, source)
        }
        "SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK" => {
            !kind_of("AIRCRAFT")
                && o.status & crate::death::status_bit("AIRBORNE_TARGET") == 0
                && r == Relationship::Enemies
                && kind_of("VEHICLE")
                && !hidden_for_special_power(list, other)
                && !appears_to_contain_friendlies(list, ctx, me, other)
        }
        "SPECIAL_BLACKLOTUS_STEAL_CASH_HACK" => {
            o.status & crate::death::status_bit("UNDER_CONSTRUCTION") == 0
                && r == Relationship::Enemies
                && kind_of("CASH_GENERATOR")
                && kind_of("CAPTURABLE")
                && !kind_of("REBUILD_HOLE")
                && !hidden_for_special_power(list, other)
                && !appears_to_contain_friendlies(list, ctx, me, other)
        }
        "SPECIAL_CASH_HACK" => {
            kind_of("STRUCTURE")
                && r == Relationship::Enemies
                && kind_of("CAPTURABLE")
                && !kind_of("REBUILD_HOLE")
                && o.status & crate::death::status_bit("UNDER_CONSTRUCTION") == 0
                && kind_of("CASH_GENERATOR")
        }
        "SPECIAL_DISGUISE_AS_VEHICLE" => {
            kind_of("VEHICLE")
                && !kind_of("AIRCRAFT")
                && !kind_of("BOAT")
                && !kind_of("CLIFF_JUMPER")
                && !has_behavior(list, ctx, other, b"RailroadBehavior")
        }
        // `canMakeObjectDefector`: a live enemy, not shrouded.
        "SPECIAL_DEFECTOR" => !kind_of("STRUCTURE") && r == Relationship::Enemies,
        "SPECIAL_REMOTE_CHARGES" | "SPECIAL_TIMED_CHARGES" | "SPECIAL_HELIX_NAPALM_BOMB" => {
            if kind_of("BRIDGE") || kind_of("BRIDGE_TOWER") {
                return false;
            }
            if !kind_of("STRUCTURE") && !kind_of("VEHICLE") {
                return false;
            }
            let Some((ability, data)) = special_ability_for_type(list, ctx, me, kind) else {
                return false;
            };
            if ability.special_object_ids.len() >= data.max_special_objects as usize {
                return false;
            }
            if has_special_object_on(list, ability, other) {
                return false;
            }
            // Neither charge may go on a target the other has charged.
            let other_kind = match kind {
                "SPECIAL_REMOTE_CHARGES" => Some("SPECIAL_TIMED_CHARGES"),
                "SPECIAL_TIMED_CHARGES" => Some("SPECIAL_REMOTE_CHARGES"),
                _ => None,
            };
            match other_kind.and_then(|k| special_ability_for_type(list, ctx, me, k)) {
                Some((ability, _)) => !has_special_object_on(list, ability, other),
                None => true,
            }
        }
        _ => false,
    }
}

/// `CommandButtonHuntUpdate::scanClosestTarget`: the victim of the button's
/// hunt, if there is one.
fn scan_closest_target(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    button: usize,
    data: &CommandButtonHuntUpdateModuleData,
) -> io::Result<Option<usize>> {
    match GUI_COMMAND_NAMES[ctx.commands.buttons[button].command] {
        "HIJACK_VEHICLE" | "CONVERT_TO_CARBOMB" | "SABOTAGE_BUILDING" => {
            scan_enter_target(list, ctx, object, button, data)
        }
        "SPECIAL_POWER" => scan_special_power_target(list, ctx, object, button, data),
        _ => Ok(None),
    }
}
