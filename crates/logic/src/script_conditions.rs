// Based on EA's ScriptConditions.cpp and Team.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ScriptConditions`: what scripts ask of the game. A condition's cached
//! answer is kept by the engine, under the condition's address.

use crate::body::{active_body_data, health};
use crate::contain::is_equivalent_to;
use crate::game_logic::is_kind_of;
use crate::object::{NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::partition::{self, CellShroudStatus, DistanceCalc};
use crate::pathfind::ai_module;
use crate::script_engine::{compare, player_named, team_named, unit_named, ConditionCache};
use crate::upgrade::{affected_by_upgrade, controlling_player, module_data, template_mask};
use iron_dunes_map::script::{Condition, Parameter};
use iron_dunes_map::script_templates::{condition, CONDITION_TEMPLATES};
use std::borrow::Cow;
use std::collections::HashSet;
use std::io;
use std::rc::Rc;

const OBJECT_STATUS_DESTROYED: u128 = 1 << 1;
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;
const OBJECT_STATUS_DISGUISED: u128 = 1 << 43;
/// `DISABLED_HELD` and `DISABLED_UNMANNED`.
const DISABLED_HELD: u32 = 1 << 3;
const DISABLED_UNMANNED: u32 = 1 << 5;
/// `LOCOMOTORSURFACE_GROUND`.
const LOCOMOTORSURFACE_GROUND: u32 = 1;
const MY_INNER_PERIMETER: &[u8] = b"[Skirmish]MyInnerPerimeter";
const MY_OUTER_PERIMETER: &[u8] = b"[Skirmish]MyOuterPerimeter";
const ENEMY_INNER_PERIMETER: &[u8] = b"[Skirmish]EnemyInnerPerimeter";
const ENEMY_OUTER_PERIMETER: &[u8] = b"[Skirmish]EnemyOuterPerimeter";

fn not_ported(c: &Condition) -> io::Error {
    let name = CONDITION_TEMPLATES
        .get(c.condition_type as usize)
        .map_or("?", |template| template.0);
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("the script condition {name} is not ported"),
    )
}

/// `playerFromParam`: resolved once for the parameter, the current enemy
/// excepted, a failure included.
fn player_from_param(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    p: &Parameter,
) -> Option<usize> {
    let key = std::ptr::from_ref(p) as usize;
    let engine = list.scripts.as_ref().expect("the script engine");
    if let Some(&cached) = engine.player_params.get(&key) {
        return cached;
    }
    let player = player_named(list, ctx, &p.string);
    if player.is_none() || p.string != crate::script_engine::THIS_PLAYER_ENEMY {
        let engine = list.scripts.as_mut().expect("the script engine");
        engine.player_params.insert(key, player);
    }
    player
}

/// `Energy::getProduction` minus `Energy::getConsumption`: power sabotage
/// zeroes production but leaves consumption in place.
fn energy_excess_at(player: &crate::player::Player, frame: u32) -> i32 {
    let production = if frame < player.power_sabotaged_till_frame {
        0
    } else {
        player.energy_production
    };
    production - player.energy_consumption
}

/// `getQualifiedTriggerAreaByName`, as an index into the map's triggers.
pub(crate) fn trigger_named(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
) -> Option<usize> {
    let engine = list.scripts.as_ref().expect("the script engine");
    let qualified;
    let name = if name == MY_INNER_PERIMETER || name == MY_OUTER_PERIMETER {
        let player = engine.current_player?;
        let start = ctx.players.players[player].mp_start_index + 1;
        let area = if name == MY_INNER_PERIMETER {
            "InnerPerimeter"
        } else {
            "OuterPerimeter"
        };
        qualified = format!("{area}{start}").into_bytes();
        &qualified
    } else if name == ENEMY_INNER_PERIMETER || name == ENEMY_OUTER_PERIMETER {
        // `getCurrentPlayer()->getCurrentEnemy()`, which may look again.
        let enemy = engine
            .current_player
            .and_then(|player| crate::ai_player::current_enemy(list, ctx, player));
        let start = enemy.map_or(-1, |enemy| ctx.players.players[enemy].mp_start_index + 1);
        let area = if name == ENEMY_INNER_PERIMETER {
            "InnerPerimeter"
        } else {
            "OuterPerimeter"
        };
        qualified = format!("{area}{start}").into_bytes();
        &qualified
    } else {
        name
    };
    ctx.terrain?
        .polygon_triggers
        .iter()
        .position(|trigger| trigger.trigger_name == name)
}

/// `isSpecialPowerTriggered`, `Midway`, `Completed` and `isUpgradeComplete`,
/// each removing what it finds: of that power or upgrade, from the named source when there is one. A named
/// source that has gone can never answer.
fn special_power_noted(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    c: &Condition,
) -> bool {
    let p = &c.parameters;
    let source = match c.condition_type {
        condition::PLAYER_TRIGGERED_SPECIAL_POWER_FROM_NAMED
        | condition::PLAYER_MIDWAY_SPECIAL_POWER_FROM_NAMED
        | condition::PLAYER_COMPLETED_SPECIAL_POWER_FROM_NAMED
        | condition::PLAYER_BUILT_UPGRADE_FROM_NAMED => match unit_named(list, &p[2].string) {
            Some(unit) => Some(list.objects[unit].id),
            None => return false,
        },
        _ => None,
    };
    let Some(player) = player_from_param(list, ctx, &p[0]) else {
        return false;
    };
    let e = crate::script_engine::engine(list);
    let notes = match c.condition_type {
        condition::PLAYER_TRIGGERED_SPECIAL_POWER
        | condition::PLAYER_TRIGGERED_SPECIAL_POWER_FROM_NAMED => &mut e.triggered_special_powers,
        condition::PLAYER_MIDWAY_SPECIAL_POWER
        | condition::PLAYER_MIDWAY_SPECIAL_POWER_FROM_NAMED => &mut e.midway_special_powers,
        condition::PLAYER_BUILT_UPGRADE | condition::PLAYER_BUILT_UPGRADE_FROM_NAMED => {
            &mut e.completed_upgrades
        }
        _ => &mut e.finished_special_powers,
    };
    let found = notes.iter().position(|(who, power, from)| {
        *who == player && *power == p[1].string && source.is_none_or(|s| s == *from)
    });
    if let Some(at) = found {
        notes.remove(at);
    }
    found.is_some()
}

/// `evaluateSkirmishSpecialPowerIsReady`: the parameter keeps the frame to
/// ask again, or -1 for a power that does not exist.
fn skirmish_special_power_ready(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    c: &Condition,
) -> io::Result<bool> {
    let parm = &c.parameters[1];
    let key = std::ptr::from_ref(parm) as usize;
    let kept = crate::script_engine::engine(list)
        .power_ready_frames
        .get(&key)
        .copied()
        .unwrap_or(parm.int);
    if kept == -1 || (kept > 0 && kept as u32 > ctx.frame) {
        return Ok(false);
    }
    let mut next = ctx.frame.wrapping_add(10 * 30) as i32;
    let Some(power) = ctx.special_powers.find(&parm.string) else {
        crate::script_engine::engine(list)
            .power_ready_frames
            .insert(key, -1);
        return Ok(false);
    };
    let Some(player) = player_from_param(list, ctx, &c.parameters[0]) else {
        return Ok(false);
    };
    for object in player_objects(ctx, player) {
        let o = &list.objects[object];
        if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 || o.disabled_mask != 0 {
            continue;
        }
        if let Some(ready_frame) =
            crate::special_power::ready_for_script(list, ctx, object, power, player)?
        {
            match ready_frame {
                None => return Ok(true),
                Some(frame) => next = next.min(frame as i32),
            }
        }
    }
    crate::script_engine::engine(list)
        .power_ready_frames
        .insert(key, next);
    Ok(false)
}

/// `Object::hasSpecialPower`: one of its modules is for that power type.
fn has_special_power(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power_type: usize,
) -> bool {
    (0..list.objects[object].modules.len()).any(|module| {
        module_data(list, ctx, object, module)
            .and_then(|data| data.special_power_module())
            .and_then(|data| data.special_power.as_deref())
            .and_then(|name| ctx.special_powers.find(name))
            .is_some_and(|power| power.power_type == power_type)
    })
}

/// `SpecialPowerModule::getPercentReady() == 1.0f`: a paused power that
/// was exactly ready reads as not quite, and otherwise the module's
/// `isReady` decides.
fn special_power_percent_ready(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &iron_dunes_data::special_power::SpecialPowerTemplate,
    player: usize,
) -> bool {
    let now = ctx.frame;
    let Some(timer) = list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            crate::module::ModuleState::SpecialPower(timer) if timer.power == power.name => {
                Some(timer)
            }
            _ => None,
        })
    else {
        return false;
    };
    if timer.paused_count > 0 && timer.paused_percent == 1.0 {
        return false;
    }
    if power.shared_synced_timer {
        let ready =
            ctx.players.players[player].get_or_start_special_power_ready_frame(&power.name, now);
        return now >= ready;
    }
    timer.paused_count == 0 && now >= timer.available_on_frame
}

/// The upgrade a command button names, by the newest template with its key.
fn command_button_upgrade(ctx: &NewObjectContext<'_>, button: usize) -> Option<usize> {
    let key = ctx.commands.buttons[button].upgrade_template?;
    ctx.upgrades
        .templates
        .iter()
        .rposition(|upgrade| upgrade.name_key == key)
}

/// One member's part of `evaluateSkirmishCommandButtonIsReady`:
/// `None` when the button cannot apply to it, else `CommandButton::isReady`.
fn command_button_member_ready(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    special_power: Option<&iron_dunes_data::special_power::SpecialPowerTemplate>,
    upgrade: Option<usize>,
) -> io::Result<Option<bool>> {
    if let Some(power) = special_power {
        if !has_special_power(list, ctx, object, power.power_type) {
            return Ok(None);
        }
        let player = controlling_player(list, ctx, object);
        if special_power_percent_ready(list, ctx, object, power, player) {
            return Ok(Some(true));
        }
    } else if upgrade.is_none() {
        return Ok(None);
    }
    if let Some(upgrade) = upgrade {
        let has = template_mask(&ctx.upgrades.templates[upgrade])
            & list.objects[object].upgrades_completed
            != 0;
        // `CommandButton::isReady` asks `affectedByUpgrade` before
        // `hasUpgrade`; keep that order.
        if affected_by_upgrade(list, ctx, object, upgrade)? && !has {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// `evaluateSkirmishCommandButtonIsReady`: every eligible member ready
/// (`all_ready`), or at least one; the player parameter is unused.
pub(crate) fn skirmish_command_button_is_ready(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team_name: &[u8],
    button_name: &[u8],
    all_ready: bool,
) -> io::Result<bool> {
    let Some(team) = team_named(list, ctx, team_name) else {
        return Ok(false);
    };
    let Some(button) = ctx.commands.find_button(button_name) else {
        return Ok(false);
    };
    let special_power = ctx.commands.buttons[button]
        .special_power
        .as_deref()
        .and_then(|name| ctx.special_powers.find(name))
        .cloned();
    let upgrade = command_button_upgrade(ctx, button);
    for member in ctx.teams.teams[team].members.clone() {
        let Some(ready) =
            command_button_member_ready(list, ctx, member, special_power.as_ref(), upgrade)?
        else {
            continue;
        };
        if ready != all_ready {
            return Ok(ready);
        }
    }
    Ok(all_ready)
}

/// The `SKIRMISH_COMMAND_BUTTON_READY_*` condition form of
/// `evaluateSkirmishCommandButtonIsReady`.
fn skirmish_command_button_ready(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    c: &Condition,
    all_ready: bool,
) -> io::Result<bool> {
    let p = &c.parameters;
    skirmish_command_button_is_ready(list, ctx, &p[1].string, &p[2].string, all_ready)
}

/// `objectTypesFromParam`: the list by that name, else the name alone.
fn object_types<'a>(list: &'a ObjectList, name: &[u8]) -> Cow<'a, [Vec<u8>]> {
    if name.is_empty() {
        return Cow::Borrowed(&[]);
    }
    let engine = list.scripts.as_ref().expect("the script engine");
    match engine.object_type_lists.get(name) {
        Some(types) => Cow::Borrowed(types.as_slice()),
        None => Cow::Owned(vec![name.to_vec()]),
    }
}

/// The template index of each of [`object_types`]'s names that exists, in
/// order, without building the list of names.
fn for_each_type_template(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    name: &[u8],
    mut f: impl FnMut(usize),
) {
    if name.is_empty() {
        return;
    }
    let engine = list.scripts.as_ref().expect("the script engine");
    match engine.object_type_lists.get(name) {
        Some(types) => types
            .iter()
            .filter_map(|t| ctx.things.find_index(t))
            .for_each(&mut f),
        None => {
            if let Some(template) = ctx.things.find_index(name) {
                f(template);
            }
        }
    }
}

/// The player's objects: every member of every team of every prototype.
pub(crate) fn player_objects(ctx: &NewObjectContext<'_>, player: usize) -> Vec<usize> {
    let mut objects = Vec::new();
    for &proto in &ctx.players.players[player].team_prototypes {
        for &team in &ctx.teams.prototypes[proto].instances {
            objects.extend_from_slice(&ctx.teams.teams[team].members);
        }
    }
    objects
}

/// How many of [`player_objects`] pass the test, visited in the same
/// order without collecting them.
fn count_player_objects(
    ctx: &NewObjectContext<'_>,
    player: usize,
    mut test: impl FnMut(usize) -> bool,
) -> usize {
    let mut count = 0;
    for &proto in &ctx.players.players[player].team_prototypes {
        for &team in &ctx.teams.prototypes[proto].instances {
            for &object in &ctx.teams.teams[team].members {
                if test(object) {
                    count += 1;
                }
            }
        }
    }
    count
}

/// `Player::getRelationship(const Team*)`: the player's override for the
/// team, then for its controlling player, else neutral.
fn player_team_relationship(
    ctx: &NewObjectContext<'_>,
    player: usize,
    team: usize,
) -> crate::player::Relationship {
    let player_data = &ctx.players.players[player];
    if let Some(&relationship) = player_data.team_relations.get(&team) {
        return relationship;
    }
    let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    player_data
        .relations
        .get(&owner)
        .copied()
        .unwrap_or(crate::player::Relationship::Neutral)
}

/// Whether any of the player's teams had a member enter or exit an area.
fn any_team_entered_or_exited(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
) -> bool {
    ctx.players.players[player]
        .team_prototypes
        .iter()
        .any(|&proto| {
            ctx.teams.prototypes[proto]
                .instances
                .iter()
                .any(|team| list.teams_entered_or_exited.contains(team))
        })
}

fn kind_of(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, name: &str) -> bool {
    is_kind_of(&ctx.things.templates[list.objects[object].template], name)
}

/// `Player::countObjectsByThingTemplate` of the types. Its
/// `ignoreUnderConstruction` defaults to TRUE, so an unfinished structure is
/// never counted; `ignoreDead` is false where the original's call omits it.
fn count_objects_of_types(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    name: &[u8],
    ignore_dead: bool,
) -> i32 {
    // The templates of [`object_types`]'s names that exist, in order, kept
    // on the stack for the usual short list: this runs for every counting
    // condition every frame.
    let mut inline = [0usize; 16];
    let mut spilled = Vec::new();
    let mut count = 0;
    for_each_type_template(list, ctx, name, |template| {
        if count < inline.len() {
            inline[count] = template;
        } else {
            if spilled.is_empty() {
                spilled.extend_from_slice(&inline);
            }
            spilled.push(template);
        }
        count += 1;
    });
    let templates: &[usize] = if count <= inline.len() {
        &inline[..count]
    } else {
        &spilled
    };
    // Whether a template matches depends on the templates alone, so each
    // answer is worked out once and kept for later calls with the same list.
    let mut cache = list.script_type_matches.0.borrow_mut();
    let things = std::ptr::from_ref(ctx.things) as usize;
    if cache.things != things {
        cache.lists.clear();
        cache.things = things;
    }
    if !cache.lists.contains_key(templates) {
        let unknown = vec![MATCH_UNKNOWN; ctx.things.templates.len()];
        cache.lists.insert(templates.to_vec(), unknown);
    }
    let table = cache.lists.get_mut(templates).expect("the list's answers");
    count_player_objects(ctx, player, |object| {
        let object = &list.objects[object];
        if ignore_dead && object.effectively_dead {
            return false;
        }
        if object.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
            return false;
        }
        let template = object.template;
        match table.get(template).copied() {
            Some(MATCH_YES) => true,
            Some(MATCH_NO) => false,
            known => {
                let equivalent = templates
                    .iter()
                    .any(|&t| is_equivalent_to(ctx, template, t));
                if known.is_some() {
                    table[template] = if equivalent { MATCH_YES } else { MATCH_NO };
                }
                equivalent
            }
        }
    }) as i32
}

const MATCH_UNKNOWN: u8 = 0;
const MATCH_NO: u8 = 1;
const MATCH_YES: u8 = 2;

/// Port-only, derived: for each list of templates a script counts, whether
/// each template counts as one of them ([`is_equivalent_to`] any), learned
/// as objects are counted. The answers depend on the thing factory alone,
/// whose address keys them. Never saved, and two lists compare equal
/// whatever it holds.
#[derive(Debug, Clone, Default)]
pub struct TypeMatches(std::cell::RefCell<TypeMatchTable>);

#[derive(Debug, Clone, Default)]
struct TypeMatchTable {
    /// The address of the thing factory the answers are for.
    things: usize,
    /// Each list's answer for every template: unknown, no or yes.
    lists: std::collections::HashMap<Vec<usize>, Vec<u8>>,
}

impl PartialEq for TypeMatches {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// `Team::hasAnyObjects`: living, and neither a projectile, inert nor a mine.
fn team_has_any_objects(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize) -> bool {
    ctx.teams.teams[team].members.iter().any(|&m| {
        let o = &list.objects[m];
        !o.effectively_dead
            && o.status & OBJECT_STATUS_DESTROYED == 0
            && !kind_of(list, ctx, m, "PROJECTILE")
            && !kind_of(list, ctx, m, "INERT")
            && !kind_of(list, ctx, m, "MINE")
    })
}

/// `Team::hasAnyUnits`: living, and neither a structure, a projectile nor a
/// mine.
fn team_has_any_units(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize) -> bool {
    ctx.teams.teams[team].members.iter().any(|&m| {
        let o = &list.objects[m];
        !o.effectively_dead
            && o.status & OBJECT_STATUS_DESTROYED == 0
            && !kind_of(list, ctx, m, "STRUCTURE")
            && !kind_of(list, ctx, m, "PROJECTILE")
            && !kind_of(list, ctx, m, "MINE")
    })
}

/// `Object::didEnterOrExit`: on this frame or the last, as scripts run
/// before the objects' updates.
fn did_enter_or_exit(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    if kind_of(list, ctx, object, "INERT") {
        return false;
    }
    let frame = list.objects[object].entered_or_exited_frame;
    frame == ctx.frame || frame == ctx.frame.wrapping_sub(1)
}

fn did_enter(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, trigger: usize) -> bool {
    did_enter_or_exit(list, ctx, object)
        && list.objects[object]
            .trigger_info
            .iter()
            .any(|info| info.entered && info.trigger == trigger)
}

fn did_exit(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, trigger: usize) -> bool {
    did_enter_or_exit(list, ctx, object)
        && list.objects[object]
            .trigger_info
            .iter()
            .any(|info| info.exited && info.trigger == trigger)
}

fn is_inside(list: &ObjectList, object: usize, trigger: usize) -> bool {
    list.objects[object]
        .trigger_info
        .iter()
        .any(|info| info.is_inside && info.trigger == trigger)
}

/// The team's members a test of an area considers: those of the surfaces
/// asked for (`locoSetMatches`, things without AI being on the ground),
/// neither dead nor inert.
fn considered_members(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    team: usize,
    which: i32,
) -> Vec<usize> {
    let which = which as u32;
    let surfaces = (which & 0x01) | ((which & 0x02) << 2);
    ctx.teams.teams[team]
        .members
        .iter()
        .copied()
        .filter(|&m| {
            let valid = ai_module(list, m).map_or(LOCOMOTORSURFACE_GROUND, |module| {
                match &list.objects[m].modules[module].state {
                    crate::module::ModuleState::Ai(ai) => ai.locomotor_set.valid_surfaces,
                    _ => 0,
                }
            });
            surfaces & valid != 0
                && !list.objects[m].effectively_dead
                && !kind_of(list, ctx, m, "INERT")
        })
        .collect()
}

/// `Team::allInside`.
fn all_inside(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    team: usize,
    trigger: usize,
    which: i32,
) -> bool {
    let members = considered_members(list, ctx, team, which);
    !members.is_empty() && members.iter().all(|&m| is_inside(list, m, trigger))
}

/// `Team::someInsideSomeOutside`.
fn some_inside_some_outside(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    team: usize,
    trigger: usize,
    which: i32,
) -> bool {
    let members = considered_members(list, ctx, team, which);
    members.iter().any(|&m| is_inside(list, m, trigger))
        && members.iter().any(|&m| !is_inside(list, m, trigger))
}

fn team_inside_partially(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    team: Option<usize>,
    trigger: Option<usize>,
    which: i32,
) -> bool {
    let (Some(team), Some(trigger)) = (team, trigger) else {
        return false;
    };
    some_inside_some_outside(list, ctx, team, trigger, which)
        || all_inside(list, ctx, team, trigger, which)
}

fn team_inside_entirely(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    team: Option<usize>,
    trigger: Option<usize>,
    which: i32,
) -> bool {
    let (Some(team), Some(trigger)) = (team, trigger) else {
        return false;
    };
    all_inside(list, ctx, team, trigger, which)
}

/// The last damage's source template: as stored, else the living source's.
fn last_attacker_template(list: &ObjectList, object: usize) -> Option<usize> {
    let body = active_body_data(&list.objects[object])?;
    body.last_damage_source_template.or_else(|| {
        let source = list.find(body.last_damage_source)?;
        Some(list.objects[source].template)
    })
}

/// `evaluateUnitHasEmptied`: on a frame right after one with riders that
/// has none. The count is not kept up to date on the frame it says so.
fn unit_has_emptied(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let id = list.objects[object].id;
    let count = crate::contain::contain_count(list, ctx, object);
    let frame = ctx.frame;
    let engine = list.scripts.as_mut().expect("the script engine");
    let Some(stats) = engine.transport_statuses.get_mut(&id) else {
        engine.transport_statuses.insert(id, (frame, count));
        return false;
    };
    if stats.0 == frame.wrapping_sub(1) && stats.1 > 0 && count == 0 {
        return true;
    }
    *stats = (frame, count);
    false
}

/// `PartitionFilterRejectByObjectStatus` on stealth: stealthed unless
/// detected or disguised.
fn is_stealthed(status: u128) -> bool {
    status & OBJECT_STATUS_STEALTHED != 0
        && status & (OBJECT_STATUS_DETECTED | OBJECT_STATUS_DISGUISED) == 0
}

/// `Object::getShroudedStatus` is clear or partly clear for the player:
/// always-visible things and those out of the partition, or one of its
/// cells is clear. The rest of its answers tell the client what to draw.
fn is_clear_for(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    player: usize,
) -> bool {
    if kind_of(list, ctx, object, "ALWAYS_VISIBLE") {
        return true;
    }
    let Some(data) = list.partition.data.get(object).and_then(Option::as_ref) else {
        return true;
    };
    data.cells
        .iter()
        .any(|&cell| list.partition.cells[cell].shroud_status(player) == CellShroudStatus::Clear)
}

/// `evaluateNamedDiscovered` for one object.
fn is_discovered_by(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    player: usize,
) -> bool {
    let o = &list.objects[object];
    o.disabled_mask & DISABLED_HELD == 0
        && !is_stealthed(o.status)
        && is_clear_for(list, ctx, object, player)
}

/// What is alive, not stealthed and on the object's side of the map's edge
/// within its vision, for sighting.
fn sighted_by(list: &ObjectList, object: usize) -> io::Result<Vec<usize>> {
    let off_map = list.objects[object].off_map;
    let range = list.objects[object].vision_range;
    partition::objects_in_range(list, object, range, DistanceCalc::Center2d, |them| {
        let o = &list.objects[them];
        Ok(!o.effectively_dead && !is_stealthed(o.status) && o.off_map == off_map)
    })
}

/// The cache a condition keeps: `Some` of its answer unless something
/// changed. `changed` tells of a change whatever the cache holds.
fn cached_answer(
    list: &ObjectList,
    c: &Condition,
    changed: impl FnOnce(u32) -> bool,
) -> Option<bool> {
    let engine = list.scripts.as_ref().expect("the script engine");
    let cache = engine
        .condition_caches
        .get(&(std::ptr::from_ref(c) as usize))
        .copied();
    let cache = cache.unwrap_or_default();
    if cache.data == 0 || changed(cache.frame) {
        return None;
    }
    match cache.data {
        1 => Some(true),
        -1 => Some(false),
        _ => None,
    }
}

fn store_answer(list: &mut ObjectList, c: &Condition, answer: bool, frame: u32) {
    store_cache(
        list,
        c,
        ConditionCache {
            data: if answer { 1 } else { -1 },
            frame,
        },
    );
}

fn store_cache(list: &mut ObjectList, c: &Condition, cache: ConditionCache) {
    let engine = list.scripts.as_mut().expect("the script engine");
    engine
        .condition_caches
        .insert(std::ptr::from_ref(c) as usize, cache);
}

/// `evaluateSkirmishPlayerHasUnitsInArea`.
fn player_has_units_in_area(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    c: &Condition,
) -> io::Result<bool> {
    let Some(trigger) = trigger_named(list, ctx, &c.parameters[1].string) else {
        return Ok(false);
    };
    let Some(player) = player_from_param(list, ctx, &c.parameters[0]) else {
        return Ok(false);
    };
    let count_frame = list.frame_object_count_changed;
    let team_changed = any_team_entered_or_exited(list, ctx, player);
    if let Some(answer) = cached_answer(list, c, |frame| team_changed || count_frame > frame) {
        return Ok(answer);
    }
    let answer = player_objects(ctx, player).into_iter().any(|m| {
        is_inside(list, m, trigger)
            && !(list.objects[m].effectively_dead
                || kind_of(list, ctx, m, "INERT")
                || kind_of(list, ctx, m, "PROJECTILE"))
    });
    store_answer(list, c, answer, count_frame);
    Ok(answer)
}

/// `evaluateSkirmishSuppliesWithinDistancePerimeter`: the most valuable
/// warehouse of the player's or the neutral side within the trigger's
/// radius plus the distance, strictly above the value.
fn supplies_value_within_distance(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    c: &Condition,
) -> io::Result<bool> {
    let p = &c.parameters;
    let Some(player) = player_from_param(list, ctx, &p[0]) else {
        return Ok(false);
    };
    let Some(trigger) = trigger_named(list, ctx, &p[2].string)
        .and_then(|area| ctx.terrain?.polygon_triggers.get(area))
    else {
        return Ok(false);
    };
    let [x, y] = trigger.center();
    let center = [x, y, crate::terrain::ground_height(ctx.terrain, x, y)];
    let distance = trigger.radius() + p[1].real;
    let mut max_value = 0.0f32;
    let found = crate::partition::objects_in_range_of_position(list, center, distance, |them| {
        let o = &list.objects[them];
        let relationship = player_team_relationship(ctx, player, o.team);
        Ok(kind_of(list, ctx, them, "STRUCTURE")
            && !o.off_map
            && (relationship == crate::player::Relationship::Neutral
                || crate::upgrade::controlling_player(list, ctx, them) == player))
    })?;
    for them in found {
        let Some(boxes) = list.objects[them]
            .modules
            .iter()
            .enumerate()
            .find_map(
                |(at, module)| match crate::upgrade::module_data(list, ctx, them, at) {
                    Some(iron_dunes_data::module::ModuleData::SupplyWarehouseDockUpdate(_)) => {
                        match &module.state {
                            crate::module::ModuleState::Dock(dock) => Some(dock.boxes_stored),
                            _ => None,
                        }
                    }
                    _ => None,
                },
            )
        else {
            continue;
        };
        // `Player::getSupplyBoxValue` is `UnsignedInt`, so the product is
        // unsigned before it becomes a `Real`.
        let value = (ctx.base_value_per_supply_box as u32).wrapping_mul(boxes as u32) as f32;
        if value > max_value {
            max_value = value;
        }
    }
    Ok(max_value > p[3].real)
}

/// `OverlordContain::getContainCount` and `getContainMax` of an activated
/// overlord both forward to the contain on its first rider; the condition
/// asks that same pair. A container kind whose accessors are not ported yet
/// has no answer, which the condition reads as false.
fn contain_count_and_max(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Option<(u32, u32)> {
    let redirected = list.objects[container].modules.iter().find_map(|module| {
        match &module.state {
            crate::module::ModuleState::Overlord(contain) if contain.redirection_activated => {
                let rider = *contain.contained.first()?;
                // `getRedirectedContain` is null when its rider has none.
                crate::contain::contain_module_data(list, ctx, rider).map(|_| rider)
            }
            _ => None,
        }
    });
    if let Some(rider) = redirected {
        return contain_count_and_max(list, ctx, rider);
    }
    let max = crate::contain::get_contain_max(list, ctx, container).ok()?;
    let count = crate::contain::contain_count(list, ctx, container);
    // The original reads both as `UnsignedInt` before comparing.
    Some((count as u32, max as u32))
}

/// `ScriptConditions::evaluateCondition`.
#[allow(clippy::too_many_lines)]
pub(crate) fn evaluate_condition(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    c: &Condition,
) -> io::Result<bool> {
    let p = &c.parameters;
    let count_frame = list.frame_object_count_changed;
    Ok(match c.condition_type {
        condition::PLAYER_ALL_DESTROYED => match player_from_param(list, ctx, &p[0]) {
            Some(player) => !ctx.players.players[player]
                .team_prototypes
                .iter()
                .any(|&proto| {
                    ctx.teams.prototypes[proto]
                        .instances
                        .iter()
                        .any(|&team| team_has_any_objects(list, ctx, team))
                }),
            None => true,
        },
        condition::PLAYER_ALL_BUILDFACILITIES_DESTROYED => {
            match player_from_param(list, ctx, &p[0]) {
                Some(player) => {
                    let facilities = build_facilities(list, ctx);
                    !player_objects(ctx, player)
                        .into_iter()
                        .any(|m| facilities.contains(&list.objects[m].template))
                }
                None => true,
            }
        }
        condition::TEAM_INSIDE_AREA_PARTIALLY => {
            let team = team_named(list, ctx, &p[0].string);
            let trigger = trigger_named(list, ctx, &p[1].string);
            team_inside_partially(list, ctx, team, trigger, p[2].int)
        }
        condition::NAMED_INSIDE_AREA | condition::NAMED_OUTSIDE_AREA => {
            let inside = match (
                unit_named(list, &p[0].string),
                trigger_named(list, ctx, &p[1].string),
                ctx.terrain,
            ) {
                (Some(unit), Some(trigger), Some(terrain)) => {
                    let [x, y, _] = list.objects[unit].position;
                    terrain.polygon_triggers[trigger].point_in_trigger([x as i32, y as i32])
                }
                _ => false,
            };
            inside == (c.condition_type == condition::NAMED_INSIDE_AREA)
        }
        condition::TEAM_DESTROYED => team_named(list, ctx, &p[0].string)
            .is_some_and(|team| !team_has_any_objects(list, ctx, team)),
        condition::NAMED_DESTROYED => match unit_named(list, &p[0].string) {
            Some(unit) => list.objects[unit].effectively_dead,
            None => crate::script_engine::did_unit_exist(list, &p[0].string),
        },
        condition::NAMED_DYING => {
            unit_named(list, &p[0].string).is_some_and(|unit| list.objects[unit].effectively_dead)
        }
        condition::NAMED_TOTALLY_DEAD => {
            unit_named(list, &p[0].string).is_none()
                && crate::script_engine::did_unit_exist(list, &p[0].string)
        }
        condition::NAMED_NOT_DESTROYED => {
            unit_named(list, &p[0].string).is_some_and(|unit| !list.objects[unit].effectively_dead)
        }
        condition::TEAM_HAS_UNITS => {
            // <This Team> or the team running this script, else any team of
            // that name.
            let desired = &p[0].string;
            let this = team_named(list, ctx, crate::script_engine::THIS_TEAM);
            if desired == crate::script_engine::THIS_TEAM {
                this.is_some_and(|team| team_has_any_units(list, ctx, team))
            } else if let Some(team) = this.filter(|&team| {
                ctx.teams.prototypes[ctx.teams.teams[team].prototype].name == *desired
            }) {
                team_has_any_units(list, ctx, team)
            } else {
                ctx.teams
                    .find_team_prototype(desired, ctx.name_keys)
                    .is_some_and(|proto| {
                        ctx.teams.prototypes[proto]
                            .instances
                            .iter()
                            .any(|&team| team_has_any_units(list, ctx, team))
                    })
            }
        }
        condition::TEAM_STATE_IS | condition::TEAM_STATE_IS_NOT => {
            team_named(list, ctx, &p[0].string).is_some_and(|team| {
                (ctx.teams.teams[team].state == p[1].string)
                    == (c.condition_type == condition::TEAM_STATE_IS)
            })
        }
        condition::TEAM_INSIDE_AREA_ENTIRELY => {
            let team = team_named(list, ctx, &p[0].string);
            let trigger = trigger_named(list, ctx, &p[1].string);
            team_inside_entirely(list, ctx, team, trigger, p[2].int)
        }
        condition::TEAM_OUTSIDE_AREA_ENTIRELY => {
            let team = team_named(list, ctx, &p[0].string);
            let trigger = trigger_named(list, ctx, &p[1].string);
            !(team_inside_entirely(list, ctx, team, trigger, p[2].int)
                || team_inside_partially(list, ctx, team, trigger, p[2].int))
        }
        condition::NAMED_ATTACKED_BY_OBJECTTYPE => {
            unit_named(list, &p[0].string).is_some_and(|unit| {
                let types = object_types(list, &p[1].string);
                attacked_by_type(list, ctx, unit, &types)
            })
        }
        condition::TEAM_ATTACKED_BY_OBJECTTYPE => {
            team_named(list, ctx, &p[0].string).is_some_and(|team| {
                let types = object_types(list, &p[1].string);
                ctx.teams.teams[team]
                    .members
                    .iter()
                    .any(|&m| attacked_by_type(list, ctx, m, &types))
            })
        }
        condition::NAMED_ATTACKED_BY_PLAYER => {
            let unit = unit_named(list, &p[0].string);
            match unit.and_then(|unit| active_body_data(&list.objects[unit])) {
                None => false,
                Some(body) => {
                    let (from, source) = (
                        body.last_damage_source_player,
                        list.find(body.last_damage_source),
                    );
                    if from.is_none() && source.is_none() {
                        false
                    } else {
                        let victim = player_from_param(list, ctx, &p[1]);
                        from == victim
                            || source
                                .is_some_and(|s| Some(controlling_player(list, ctx, s)) == victim)
                    }
                }
            }
        }
        condition::TEAM_ATTACKED_BY_PLAYER => match team_named(list, ctx, &p[0].string) {
            None => false,
            Some(team) => {
                let mut attacked = false;
                for m in ctx.teams.teams[team].members.clone() {
                    let Some(body) = active_body_data(&list.objects[m]) else {
                        continue;
                    };
                    let Some(source) = list.find(body.last_damage_source) else {
                        continue;
                    };
                    let victim = player_from_param(list, ctx, &p[1]);
                    if Some(controlling_player(list, ctx, source)) == victim {
                        attacked = true;
                        break;
                    }
                }
                attacked
            }
        },
        // `TheVictoryConditions`' local queries; outside a multiplayer game
        // no single alliance is ever found and none holds.
        condition::MULTIPLAYER_ALLIED_VICTORY => crate::frame::is_local_allied_victory(list, ctx),
        condition::MULTIPLAYER_ALLIED_DEFEAT => crate::frame::is_local_allied_defeat(list, ctx),
        condition::MULTIPLAYER_PLAYER_DEFEAT => {
            crate::frame::is_local_defeat(ctx) && !crate::frame::is_local_allied_defeat(list, ctx)
        }
        condition::PLAYER_ACQUIRED_SCIENCE => {
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let science = ctx.name_keys.name_to_key(&p[1].string);
            let notes = &mut crate::script_engine::engine(list).acquired_sciences;
            match notes.iter().position(|&note| note == (player, science)) {
                Some(at) => {
                    notes.remove(at);
                    true
                }
                None => false,
            }
        }
        condition::PLAYER_HAS_SCIENCEPURCHASEPOINTS => player_from_param(list, ctx, &p[0])
            .is_some_and(|player| ctx.players.players[player].science_purchase_points >= p[1].int),
        condition::PLAYER_CAN_PURCHASE_SCIENCE => {
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let science = ctx.name_keys.name_to_key(&p[1].string);
            ctx.sciences.find(science).is_some_and(|_| {
                ctx.players.players[player].is_capable_of_purchasing_science(ctx.sciences, science)
            })
        }
        condition::SKIRMISH_SUPPLIES_VALUE_WITHIN_DISTANCE => {
            supplies_value_within_distance(list, ctx, c)?
        }
        condition::SKIRMISH_TECH_BUILDING_WITHIN_DISTANCE => {
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            // The first answer stands for good.
            if let Some(answer) = cached_answer(list, c, |_| false) {
                return Ok(answer);
            }
            let Some(trigger) = trigger_named(list, ctx, &p[2].string)
                .and_then(|area| ctx.terrain?.polygon_triggers.get(area))
            else {
                return Ok(false);
            };
            let [x, y] = trigger.center();
            let center = [x, y, crate::terrain::ground_height(ctx.terrain, x, y)];
            let radius = trigger.radius() + p[1].real;
            // `PartitionFilterPlayerAffiliation(player, ALLOW_ALLIES,
            // false)` rejects allies; neutral and enemy tech buildings pass
            // (`PartitionManager.cpp:5090-5119`). A team relationship
            // override wins over the player relationship
            // (`Player::getRelationship`).
            let found = crate::partition::closest_object_to_position(list, center, radius, |o| {
                let owner = crate::upgrade::controlling_player(list, ctx, o);
                let relationship =
                    ctx.players.players[player].get_relationship(ctx.teams, list.objects[o].team);
                Ok(kind_of(list, ctx, o, "TECH_BUILDING")
                    && owner != player
                    && relationship != crate::player::Relationship::Allies
                    && !list.objects[o].off_map)
            })?;
            store_answer(list, c, found.is_some(), 0);
            found.is_some()
        }
        condition::BUILT_BY_PLAYER => {
            if let Some(answer) = cached_answer(list, c, |frame| count_frame != frame) {
                return Ok(answer);
            }
            let Some(player) = player_from_param(list, ctx, &p[1]) else {
                return Ok(false);
            };
            if ctx.things.find_index(&p[0].string).is_none() {
                return Ok(false);
            }
            let answer = count_objects_of_types(list, ctx, player, &p[0].string, false) != 0;
            store_answer(list, c, answer, count_frame);
            answer
        }
        condition::NAMED_CREATED => unit_named(list, &p[0].string).is_some(),
        condition::TEAM_CREATED => {
            team_named(list, ctx, &p[0].string).is_some_and(|team| ctx.teams.teams[team].created)
        }
        condition::UNIT_HEALTH => match unit_named(list, &p[0].string) {
            Some(unit) => match active_body_data(&list.objects[unit]) {
                Some(body) => {
                    let (current, initial) = (health(&list.objects[unit]), body.initial_health);
                    let percent = ((current * 100.0 + initial / 2.0) / initial) as i32;
                    compare(p[1].int, percent, p[2].int)
                }
                None => false,
            },
            None => false,
        },
        condition::PLAYER_HAS_CREDITS => {
            // The credits come first in the comparison, as the original has it.
            player_from_param(list, ctx, &p[2]).is_some_and(|player| {
                compare(p[1].int, p[0].int, ctx.players.players[player].money as i32)
            })
        }
        condition::NAMED_DISCOVERED => {
            let unit = unit_named(list, &p[0].string);
            let player = player_from_param(list, ctx, &p[1]);
            match (unit, player) {
                (Some(unit), Some(player)) => is_discovered_by(list, ctx, unit, player),
                _ => false,
            }
        }
        condition::TEAM_DISCOVERED => {
            let team = team_named(list, ctx, &p[0].string);
            let player = player_from_param(list, ctx, &p[1]);
            match (team, player) {
                (Some(team), Some(player)) => ctx.teams.teams[team]
                    .members
                    .iter()
                    .any(|&m| is_discovered_by(list, ctx, m, player)),
                _ => false,
            }
        }
        condition::BUILDING_ENTERED_BY_PLAYER => {
            let Some(unit) = unit_named(list, &p[1].string) else {
                return Ok(false);
            };
            let mask = crate::contain::player_entered_mask(list, unit);
            if mask == 0 {
                return Ok(false);
            }
            player_from_param(list, ctx, &p[0]).is_some_and(|player| mask == 1 << player)
        }
        condition::ENEMY_SIGHTED => {
            if p.len() < 3 {
                return Ok(false);
            }
            let (Some(unit), Some(player)) = (
                unit_named(list, &p[0].string),
                player_from_param(list, ctx, &p[2]),
            ) else {
                return Ok(false);
            };
            // `Parameter`'s relations; nothing passes any other.
            let wanted = match p[1].int {
                0 => crate::player::Relationship::Enemies,
                1 => crate::player::Relationship::Neutral,
                2 => crate::player::Relationship::Allies,
                _ => return Ok(false),
            };
            sighted_by(list, unit)?.into_iter().any(|them| {
                crate::contain::relationship(list, ctx, unit, them) == wanted
                    && controlling_player(list, ctx, them) == player
            })
        }
        condition::TYPE_SIGHTED => {
            let (Some(unit), Some(player)) = (
                unit_named(list, &p[0].string),
                player_from_param(list, ctx, &p[2]),
            ) else {
                return Ok(false);
            };
            let types = object_types(list, &p[1].string);
            sighted_by(list, unit)?.into_iter().any(|them| {
                controlling_player(list, ctx, them) == player
                    && types
                        .iter()
                        .any(|t| *t == ctx.things.templates[list.objects[them].template].name)
            })
        }
        condition::NAMED_BUILDING_IS_EMPTY => unit_named(list, &p[0].string).is_some_and(|unit| {
            crate::contain::has_contain(list, ctx, unit)
                && crate::contain::contain_count(list, ctx, unit) == 0
        }),
        condition::NAMED_OWNED_BY_PLAYER => {
            let player = player_from_param(list, ctx, &p[1]);
            let unit = unit_named(list, &p[0].string);
            match (player, unit) {
                (Some(player), Some(unit)) => controlling_player(list, ctx, unit) == player,
                _ => false,
            }
        }
        condition::TEAM_OWNED_BY_PLAYER => {
            let player = player_from_param(list, ctx, &p[1]);
            let team = team_named(list, ctx, &p[0].string);
            match (player, team) {
                (Some(player), Some(team)) => {
                    ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner == player
                }
                _ => false,
            }
        }
        condition::PLAYER_HAS_N_OR_FEWER_BUILDINGS => player_from_param(list, ctx, &p[0])
            .is_some_and(|player| {
                let count = player_objects(ctx, player)
                    .into_iter()
                    .filter(|&m| kind_of(list, ctx, m, "STRUCTURE"))
                    .count() as i32;
                p[1].int >= count
            }),
        condition::PLAYER_HAS_N_OR_FEWER_FACTION_BUILDINGS => player_from_param(list, ctx, &p[0])
            .is_some_and(|player| {
                let count = player_objects(ctx, player)
                    .into_iter()
                    .filter(|&m| {
                        kind_of(list, ctx, m, "MP_COUNT_FOR_VICTORY")
                            && kind_of(list, ctx, m, "STRUCTURE")
                    })
                    .count() as i32;
                p[1].int >= count
            }),
        condition::PLAYER_HAS_POWER | condition::PLAYER_HAS_NO_POWER => {
            let frame = ctx.frame;
            let power = player_from_param(list, ctx, &p[0])
                .is_some_and(|player| ctx.players.players[player].has_sufficient_power(frame));
            power == (c.condition_type == condition::PLAYER_HAS_POWER)
        }
        condition::NAMED_REACHED_WAYPOINTS_END => unit_named(list, &p[0].string)
            .is_some_and(|unit| completed_path(list, ctx, unit, &p[1].string)),
        condition::TEAM_REACHED_WAYPOINTS_END => {
            team_named(list, ctx, &p[0].string).is_some_and(|team| {
                ctx.teams.teams[team]
                    .members
                    .iter()
                    .any(|&m| completed_path(list, ctx, m, &p[1].string))
            })
        }
        // Nothing is selected without the client's interface.
        condition::NAMED_SELECTED => false,
        // Zero Hour's `evaluateMissionAttempts` is a hardcoded false stub.
        condition::MISSION_ATTEMPTS => false,
        // The general-selection conditions are retired; the original returns
        // false for both.
        condition::DEFUNCT_PLAYER_SELECTED_GENERAL
        | condition::DEFUNCT_PLAYER_SELECTED_GENERAL_FROM_NAMED => false,
        condition::NAMED_ENTERED_AREA => {
            match (
                unit_named(list, &p[0].string),
                trigger_named(list, ctx, &p[1].string),
            ) {
                (Some(unit), Some(trigger)) => did_enter(list, ctx, unit, trigger),
                _ => false,
            }
        }
        condition::NAMED_EXITED_AREA => {
            match (
                unit_named(list, &p[0].string),
                trigger_named(list, ctx, &p[1].string),
            ) {
                (Some(unit), Some(trigger)) => did_exit(list, ctx, unit, trigger),
                _ => false,
            }
        }
        condition::TEAM_ENTERED_AREA_ENTIRELY
        | condition::TEAM_ENTERED_AREA_PARTIALLY
        | condition::TEAM_EXITED_AREA_ENTIRELY
        | condition::TEAM_EXITED_AREA_PARTIALLY => {
            let (Some(team), Some(trigger)) = (
                team_named(list, ctx, &p[0].string),
                trigger_named(list, ctx, &p[1].string),
            ) else {
                return Ok(false);
            };
            if !list.teams_entered_or_exited.contains(&team) {
                return Ok(false);
            }
            let members = considered_members(list, ctx, team, p[2].int);
            match c.condition_type {
                condition::TEAM_ENTERED_AREA_ENTIRELY => {
                    members.iter().any(|&m| did_enter(list, ctx, m, trigger))
                        && !members.iter().any(|&m| {
                            !did_enter(list, ctx, m, trigger) && !is_inside(list, m, trigger)
                        })
                }
                condition::TEAM_ENTERED_AREA_PARTIALLY => {
                    members.iter().any(|&m| did_enter(list, ctx, m, trigger))
                }
                condition::TEAM_EXITED_AREA_ENTIRELY => {
                    members.iter().any(|&m| did_exit(list, ctx, m, trigger))
                        && !members.iter().any(|&m| {
                            !did_exit(list, ctx, m, trigger) && is_inside(list, m, trigger)
                        })
                }
                _ => members.iter().any(|&m| did_exit(list, ctx, m, trigger)),
            }
        }
        condition::PLAYER_HAS_OBJECT_COMPARISON => {
            if let Some(answer) = cached_answer(list, c, |frame| count_frame != frame) {
                return Ok(answer);
            }
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let count = count_objects_of_types(list, ctx, player, &p[3].string, false);
            let answer = compare(p[1].int, count, p[2].int);
            store_answer(list, c, answer, count_frame);
            answer
        }
        // `TheTacticalView->isCameraMovementFinished()`: with no view, no
        // camera moves.
        condition::CAMERA_MOVEMENT_FINISHED => crate::script_engine::view(list)
            .is_none_or(|v| v.0.borrow().is_camera_movement_finished()),
        // Logic never plays the video, so it is complete.
        condition::HAS_FINISHED_VIDEO => true,
        // `evaluateSpeechHasCompleted` and `evaluateAudioHasCompleted`
        // (`ScriptConditions.cpp:1448-1462`): the event's length from when
        // it is first asked about, not when it played.
        condition::HAS_FINISHED_SPEECH => {
            crate::script_engine::is_audio_complete(list, ctx.frame, &p[0].string, true)
        }
        condition::HAS_FINISHED_AUDIO => {
            crate::script_engine::is_audio_complete(list, ctx.frame, &p[0].string, false)
        }
        condition::PLAYER_TRIGGERED_SPECIAL_POWER
        | condition::PLAYER_TRIGGERED_SPECIAL_POWER_FROM_NAMED
        | condition::PLAYER_MIDWAY_SPECIAL_POWER
        | condition::PLAYER_MIDWAY_SPECIAL_POWER_FROM_NAMED
        | condition::PLAYER_COMPLETED_SPECIAL_POWER
        | condition::PLAYER_COMPLETED_SPECIAL_POWER_FROM_NAMED
        | condition::PLAYER_BUILT_UPGRADE
        | condition::PLAYER_BUILT_UPGRADE_FROM_NAMED => special_power_noted(list, ctx, c),
        condition::SKIRMISH_SPECIAL_POWER_READY => skirmish_special_power_ready(list, ctx, c)?,
        // `evaluateMusicHasCompleted`: `TheAudio->hasMusicTrackCompleted`.
        // With no audio no track ever completes.
        condition::MUSIC_TRACK_HAS_COMPLETED => crate::script_engine::view(list).is_some_and(|v| {
            v.0.borrow()
                .has_music_track_completed(&p[0].string, p[1].int)
        }),
        condition::PLAYER_LOST_OBJECT_TYPE => {
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let mut templates = 0;
            for_each_type_template(list, ctx, &p[1].string, |_| templates += 1);
            if templates == 0 {
                return Ok(false);
            }
            let count = count_objects_of_types(list, ctx, player, &p[1].string, true);
            // getObjectCount: an inactive player pretends to have none.
            let active = !ctx.players.players[player].is_player_dead;
            let key = (player, p[1].string.clone());
            let e = crate::script_engine::engine(list);
            let current = if active {
                e.object_counts.get(&key).copied().unwrap_or(0)
            } else {
                0
            };
            if count != current {
                e.object_counts.insert(key, count);
            }
            count < current
        }
        // The original counts nothing here.
        condition::PLAYER_DESTROYED_N_BUILDINGS_PLAYER => false,
        condition::PLAYER_HAS_COMPARISON_UNIT_TYPE_IN_TRIGGER_AREA => {
            if p.len() < 5 {
                return Ok(false);
            }
            let Some(trigger) = trigger_named(list, ctx, &p[4].string) else {
                return Ok(false);
            };
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let team_changed = any_team_entered_or_exited(list, ctx, player);
            if let Some(answer) =
                cached_answer(list, c, |frame| team_changed || count_frame > frame)
            {
                return Ok(answer);
            }
            let types = object_types(list, &p[3].string);
            let count = player_objects(ctx, player)
                .into_iter()
                .filter(|&m| {
                    let name = &ctx.things.templates[list.objects[m].template].name;
                    types.iter().any(|t| t == name)
                        && is_inside(list, m, trigger)
                        && (!(list.objects[m].effectively_dead || kind_of(list, ctx, m, "INERT"))
                            || kind_of(list, ctx, m, "CRATE"))
                })
                .count() as i32;
            let answer = compare(p[1].int, count, p[2].int);
            store_answer(list, c, answer, count_frame);
            answer
        }
        condition::PLAYER_HAS_COMPARISON_UNIT_KIND_IN_TRIGGER_AREA => {
            if p.len() < 5 {
                return Ok(false);
            }
            let Some(trigger) = trigger_named(list, ctx, &p[4].string) else {
                return Ok(false);
            };
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let team_changed = any_team_entered_or_exited(list, ctx, player);
            if let Some(answer) =
                cached_answer(list, c, |frame| team_changed || count_frame > frame)
            {
                return Ok(answer);
            }
            let kind = iron_dunes_data::thing::KIND_OF_NAMES[p[3].int as usize];
            let count = player_objects(ctx, player)
                .into_iter()
                .filter(|&m| {
                    kind_of(list, ctx, m, kind)
                        && is_inside(list, m, trigger)
                        && !(list.objects[m].effectively_dead || kind_of(list, ctx, m, "INERT"))
                })
                .count() as i32;
            // The original keeps the frame here where it means its answer,
            // and so always counts again.
            store_cache(
                list,
                c,
                ConditionCache {
                    data: count_frame as i32,
                    frame: 0,
                },
            );
            compare(p[1].int, count, p[2].int)
        }
        condition::UNIT_EMPTIED => match unit_named(list, &p[0].string) {
            Some(unit) => unit_has_emptied(list, ctx, unit),
            None => false,
        },
        condition::PLAYER_POWER_COMPARE_PERCENT => {
            let frame = ctx.frame;
            player_from_param(list, ctx, &p[0]).is_some_and(|player| {
                let ratio = ctx.players.players[player].energy_supply_ratio_at(frame);
                // Retail multiplies by the rounded reciprocal `0.01f`
                // instead of dividing by 100 (0x619b5a-0x619b63).
                let test = p[2].int as f32 * 0.01;
                match p[1].int {
                    0 => ratio < test,
                    1 => ratio <= test,
                    2 => ratio == test,
                    3 => ratio >= test,
                    4 => ratio > test,
                    5 => ratio != test,
                    _ => false,
                }
            })
        }
        condition::PLAYER_EXCESS_POWER_COMPARE_VALUE => {
            let frame = ctx.frame;
            player_from_param(list, ctx, &p[0]).is_some_and(|player| {
                compare(
                    p[1].int,
                    energy_excess_at(&ctx.players.players[player], frame),
                    p[2].int,
                )
            })
        }
        condition::UNIT_HAS_OBJECT_STATUS => unit_named(list, &p[0].string)
            .is_some_and(|unit| list.objects[unit].status & u128::from(p[1].object_status) != 0),
        condition::TEAM_ALL_HAS_OBJECT_STATUS | condition::TEAM_SOME_HAVE_OBJECT_STATUS => {
            let entire = c.condition_type == condition::TEAM_ALL_HAS_OBJECT_STATUS;
            team_named(list, ctx, &p[0].string).is_some_and(|team| {
                let has = |&m: &usize| list.objects[m].status & u128::from(p[1].object_status) != 0;
                let members = &ctx.teams.teams[team].members;
                if entire {
                    members.iter().all(has)
                } else {
                    members.iter().any(has)
                }
            })
        }
        condition::SKIRMISH_VALUE_IN_AREA => {
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let Some(trigger) = trigger_named(list, ctx, &p[3].string) else {
                return Ok(false);
            };
            let team_changed = any_team_entered_or_exited(list, ctx, player);
            if let Some(answer) =
                cached_answer(list, c, |frame| team_changed || count_frame != frame)
            {
                return Ok(answer);
            }
            let total: i32 = player_objects(ctx, player)
                .into_iter()
                .filter(|&m| {
                    !kind_of(list, ctx, m, "INERT")
                        && is_inside(list, m, trigger)
                        && !list.objects[m].effectively_dead
                })
                .map(|m| i32::from(ctx.things.templates[list.objects[m].template].build_cost))
                .sum();
            let answer = compare(p[1].int, total, p[2].int);
            store_answer(list, c, answer, count_frame);
            answer
        }
        condition::SKIRMISH_PLAYER_FACTION => player_from_param(list, ctx, &p[0])
            .is_some_and(|player| ctx.players.players[player].side == p[1].string),
        condition::SKIRMISH_NAMED_AREA_EXIST => trigger_named(list, ctx, &p[1].string).is_some(),
        condition::SKIRMISH_COMMAND_BUTTON_READY_ALL => {
            skirmish_command_button_ready(list, ctx, c, true)?
        }
        condition::SKIRMISH_COMMAND_BUTTON_READY_PARTIAL => {
            skirmish_command_button_ready(list, ctx, c, false)?
        }
        condition::SKIRMISH_UNOWNED_FACTION_UNIT_EXISTS => {
            let count = player_objects(ctx, 0)
                .into_iter()
                .filter(|&m| list.objects[m].disabled_mask & DISABLED_UNMANNED != 0)
                .count() as i32;
            compare(p[1].int, count, p[2].int)
        }
        condition::SKIRMISH_PLAYER_HAS_COMPARISON_GARRISONED => {
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let count = player_objects(ctx, player)
                .into_iter()
                .filter(|&m| {
                    partition::is_garrisonable(list, ctx, m)
                        && crate::contain::contain_count(list, ctx, m) > 0
                })
                .count() as i32;
            compare(p[1].int, count, p[2].int)
        }
        condition::SKIRMISH_PLAYER_HAS_COMPARISON_CAPTURED_UNITS => {
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let count = player_objects(ctx, player)
                .into_iter()
                .filter(|&m| list.objects[m].captured)
                .count() as i32;
            compare(p[1].int, count, p[2].int)
        }
        condition::START_POSITION_IS => player_from_param(list, ctx, &p[0]).is_some_and(|player| {
            // `evaluateSkirmishStartPosition`: externally 1, 2, 3; internally
            // 0, 1, 2.
            p[1].int - 1 == ctx.players.players[player].mp_start_index
        }),
        condition::SKIRMISH_PLAYER_HAS_UNITS_IN_AREA => player_has_units_in_area(list, ctx, c)?,
        condition::SKIRMISH_PLAYER_IS_OUTSIDE_AREA => {
            if player_from_param(list, ctx, &p[0]).is_none()
                || trigger_named(list, ctx, &p[1].string).is_none()
            {
                return Ok(false);
            }
            !player_has_units_in_area(list, ctx, c)?
        }
        condition::SKIRMISH_PLAYER_HAS_BEEN_ATTACKED_BY_PLAYER => {
            let (player, from) = (
                player_from_param(list, ctx, &p[0]),
                player_from_param(list, ctx, &p[1]),
            );
            match (player, from) {
                (Some(player), Some(from)) => {
                    ctx.players.players[player].attacked_by.contains(&from)
                }
                _ => false,
            }
        }
        condition::BRIDGE_BROKEN => {
            list.bridge_damage_states_changed
                && unit_named(list, &p[0].string)
                    .is_some_and(|unit| crate::bridge::bridge_just_changed(list, unit, true))
        }
        condition::BRIDGE_REPAIRED => {
            list.bridge_damage_states_changed
                && unit_named(list, &p[0].string)
                    .is_some_and(|unit| crate::bridge::bridge_just_changed(list, unit, false))
        }
        condition::SUPPLY_SOURCE_SAFE => {
            let frame = ctx.frame;
            if let Some(answer) = cached_answer(list, c, |custom| frame > custom) {
                return Ok(answer);
            }
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let safe = crate::ai_player::is_supply_source_safe(list, ctx, player, p[1].int)?;
            store_answer(list, c, safe, frame + 2 * 30);
            safe
        }
        condition::SUPPLY_SOURCE_ATTACKED => {
            let Some(player) = player_from_param(list, ctx, &p[0]) else {
                return Ok(false);
            };
            let frame = ctx.frame;
            ctx.players.players[player]
                .is_supply_source_attacked(list, ctx.teams, ctx.things, frame)
        }
        // `evaluateNamedHasFreeContainerSlots`: `getContainCount()` is below
        // `getContainMax()`. A container kind whose accessors this port has
        // not written has no free-slot answer rather than an error, as the
        // original's virtual accessors never fail.
        condition::NAMED_HAS_FREE_CONTAINER_SLOTS => {
            unit_named(list, &p[0].string).is_some_and(|unit| {
                contain_count_and_max(list, ctx, unit).is_some_and(|(count, max)| count < max)
            })
        }
        _ => return Err(not_ported(c)),
    })
}

/// `ThingTemplate::isBuildFacility`, of every template: what a prerequisite
/// names, and command centers.
fn build_facilities(list: &mut ObjectList, ctx: &NewObjectContext<'_>) -> Rc<HashSet<usize>> {
    let engine = list.scripts.as_mut().expect("the script engine");
    Rc::clone(engine.build_facilities.get_or_insert_with(|| {
        let mut facilities = HashSet::new();
        for (index, thing) in ctx.things.templates.iter().enumerate() {
            if kind_of!(thing, "COMMANDCENTER") {
                facilities.insert(index);
            }
            for prerequisite in &thing.prerequisites {
                for unit in &prerequisite.units {
                    facilities.extend(ctx.things.find_index(unit));
                }
            }
        }
        Rc::new(facilities)
    }))
}

/// Whether the last damage came from something of the types.
fn attacked_by_type(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    types: &[Vec<u8>],
) -> bool {
    last_attacker_template(list, object).is_some_and(|template| {
        types
            .iter()
            .any(|t| *t == ctx.things.templates[template].name)
    })
}

/// `getCompletedWaypoint`'s path labels include the path.
fn completed_path(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    path: &[u8],
) -> bool {
    let Some(module) = ai_module(list, object) else {
        return false;
    };
    let crate::module::ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        return false;
    };
    let (Some(waypoint), Some(terrain)) = (ai.completed_waypoint, ctx.terrain) else {
        return false;
    };
    terrain.waypoints[waypoint]
        .path_labels
        .iter()
        .any(|label| label == path)
}
