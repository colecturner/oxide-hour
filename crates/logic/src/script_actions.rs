// Based on EA's ScriptActions.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ScriptActions`: what scripts do to the game. The camera, sound, radar
//! events, captions and the rest of the client's are not part of the game's
//! logic.

use crate::body::{attempt_damage, DamageInfo};
use crate::death::kill;
use crate::destroy::destroy_object;
use crate::module::{
    AiStateId, CommandSource, GuardMode, GuardTarget, ModuleKind, ModuleState, LOCOMOTORSET_NORMAL,
};
use crate::object::{new_object, set_position, NewObjectContext, ObjectList};
use crate::partition::SightingInfo;
use crate::player::{AiKind, PlayerType, Relationship};
use crate::script_engine::{
    append_sequential_script, engine, find_script_by_name, notify_of_team_destruction,
    player_named, remove_all_object_sequential_scripts, set_sequential_timer,
    skirmish_enemy_player, team_named, unit_named, SequentialScript,
};
use iron_dunes_data::command::{COMMAND_OPTION_NAMES, GUI_COMMAND_NAMES};
use iron_dunes_data::module::ModuleData;
use iron_dunes_map::script::ScriptAction;
use iron_dunes_map::script_templates::{action, ACTION_TEMPLATES};
use std::io;

/// `NO_MAX_SHOTS_LIMIT`.
const NO_MAX_SHOTS_LIMIT: i32 = 0x7fff_ffff;
/// `DISABLED_HELD` and `DISABLED_UNMANNED`.
const DISABLED_HELD: usize = 3;
const DISABLED_UNMANNED: usize = 5;
/// `DISABLED_SUBDUED`.
const DISABLED_SUBDUED: usize = 10;
const LOGICFRAMES_PER_SECOND: f32 = 30.0;

/// `AttackPriorityInfo`'s default and the relation a script gives as a number.
fn relation(value: i32) -> Relationship {
    match value {
        0 => Relationship::Enemies,
        1 => Relationship::Neutral,
        _ => Relationship::Allies,
    }
}

fn waypoint_location(ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<[f32; 3]> {
    let terrain = ctx.terrain?;
    terrain
        .waypoints
        .iter()
        .find(|waypoint| waypoint.name == name)
        .map(|waypoint| waypoint.location)
}

/// The player by name if there is one, else every human player.
fn player_or_humans(list: &ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> Vec<usize> {
    if !name.is_empty() {
        if let Some(player) = player_named(list, ctx, name) {
            return vec![player];
        }
    }
    (0..ctx.players.player_count)
        .filter(|&i| ctx.players.players[i].player_type == PlayerType::Human)
        .collect()
}

/// `getHumanPlayerMask` where no player is named. The retail form starts
/// from an uninitialized mask; this is what it means to do.
fn player_mask_or_humans(list: &ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> u16 {
    player_or_humans(list, ctx, name)
        .into_iter()
        .fold(0, |mask, player| mask | 1 << player)
}

/// `doRevealMapAtWaypoint` and `doShroudMapAtWaypoint`: done and undone.
fn pulse_at_waypoint(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    a: &ScriptAction,
    reveal: bool,
) {
    let Some(location) = waypoint_location(ctx, &a.parameters[0].string) else {
        return;
    };
    let mask = player_mask_or_humans(list, ctx, &a.parameters[2].string);
    let sighting = SightingInfo {
        location,
        how_far: a.parameters[1].real,
        for_whom: mask,
        data: 0,
    };
    let count = ctx.players.player_count;
    if reveal {
        list.partition.shroud_reveal(&sighting, count, true);
        list.partition.shroud_reveal(&sighting, count, false);
    } else {
        list.partition.shroud_cover(&sighting, count, true);
        list.partition.shroud_cover(&sighting, count, false);
    }
}

/// `doNamedMapReveal` and `undoNamedMapReveal`: for its player only.
fn named_reveal(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], add: bool) {
    let Some(reveal) = engine(list)
        .named_reveals
        .iter()
        .find(|reveal| reveal.name == name)
        .cloned()
    else {
        return;
    };
    let Some(location) = waypoint_location(ctx, &reveal.waypoint) else {
        return;
    };
    let Some(player) = player_named(list, ctx, &reveal.player) else {
        return;
    };
    let sighting = SightingInfo {
        location,
        how_far: reveal.radius,
        for_whom: 1 << player,
        data: 0,
    };
    list.partition
        .shroud_reveal(&sighting, ctx.players.player_count, add);
}

/// `doSetMoney` and `doGiveMoney`'s `Money::deposit`, without the sound.
/// `Money::deposit` (Money.cpp:77-100) records only academy income, never
/// `ScoreKeeper::addMoneyEarned`, so script money isn't supplies collected
/// (the callers that are: SupplyCenterDockUpdate.cpp:113,
/// AutoDepositUpdate.cpp:127/172, the crates, the hacks, the bounty).
fn deposit(ctx: &mut NewObjectContext<'_>, player: usize, amount: u32) {
    let p = &mut ctx.players.players[player];
    p.money = p.money.wrapping_add(amount);
}

/// `damageTeamMembers` and `doNamedDamage`'s damage.
fn unresistable(amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: iron_dunes_data::armor::DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "UNRESISTABLE")
            .expect("the unresistable damage type"),
        death_type: iron_dunes_data::armor::DEATH_NAMES
            .iter()
            .position(|&name| name == "NORMAL")
            .expect("the normal death"),
        source: None,
        amount,
        kill: false,
        status_type: 0,
    }
}

/// `Team::deleteTeam`. A default team's containers empty first, so the
/// members' teams do not change under this.
fn delete_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    ignore_dead: bool,
) -> io::Result<()> {
    let proto = ctx.teams.teams[team].prototype;
    let owner = ctx.teams.prototypes[proto].owner;
    if ctx.players.players[owner].default_team == Some(team) {
        crate::contain::evacuate_all(list, ctx, &ctx.teams.teams[team].members.clone())?;
    }
    for member in ctx.teams.teams[team].members.clone() {
        if !(ignore_dead && list.objects[member].effectively_dead) {
            destroy_object(list, ctx, member)?;
        }
    }
    Ok(())
}

/// `Team::killTeam`: containers empty, then the members die but for those
/// dead already, and beacons (which die by being destroyed). Tech
/// buildings go neutral.
fn kill_team(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> io::Result<()> {
    let members = ctx.teams.teams[team].members.clone();
    crate::contain::evacuate_all(list, ctx, &members)?;
    for member in ctx.teams.teams[team].members.clone() {
        let o = &list.objects[member];
        if o.status & crate::object::OBJECT_STATUS_DESTROYED != 0 || o.effectively_dead {
            continue;
        }
        let thing = &ctx.things.templates[o.template];
        if crate::game_logic::is_kind_of(thing, "TECH_BUILDING") {
            if let Some(neutral) = ctx.players.players[0].default_team {
                crate::capture::set_team(list, ctx, member, neutral)?;
            }
            continue;
        }
        kill(list, ctx, member)?;
    }
    Ok(())
}

/// `getClosestWaypointOnPath`: the first of the nearest in the list.
fn closest_waypoint_on_path(
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
    label: &[u8],
) -> Option<usize> {
    if label.is_empty() {
        return None;
    }
    let mut closest: Option<(usize, f32)> = None;
    for (i, way) in ctx.terrain?.waypoints.iter().enumerate() {
        if !way
            .path_labels
            .iter()
            .any(|l| l.eq_ignore_ascii_case(label))
        {
            continue;
        }
        let [dx, dy] = [way.location[0] - pos[0], way.location[1] - pos[1]];
        let dist = dx * dx + dy * dy;
        if closest.is_none_or(|(_, best)| dist < best) {
            closest = Some((i, dist));
        }
    }
    closest.map(|(i, _)| i)
}

/// The team's center, the average of every member's position as the
/// skirmish approach actions compute it. None when the team is empty.
fn team_member_average(list: &ObjectList, members: &[usize]) -> Option<[f32; 3]> {
    if members.is_empty() {
        return None;
    }
    let mut sum = [0.0f32; 3];
    for &member in members {
        for (total, value) in sum.iter_mut().zip(list.objects[member].position) {
            *total += value;
        }
    }
    Some(sum.map(|total| total / members.len() as f32))
}

/// `doTeamFollowSkirmishApproachPath`'s and
/// `doTeamMoveToSkirmishApproachPath`'s common waypoint: the team's center,
/// then `waypointPathLabel + (enemyPlayer->getMpStartIndex() + 1)` as
/// `AsciiString::format` makes it.
fn skirmish_approach_waypoint(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    path_label: &[u8],
) -> Option<usize> {
    let center = team_member_average(list, &ctx.teams.teams[team].members)?;
    let enemy = skirmish_enemy_player(list, ctx)?;
    let mut label = path_label.to_vec();
    label.extend_from_slice(
        (ctx.players.players[enemy].mp_start_index + 1)
            .to_string()
            .as_bytes(),
    );
    closest_waypoint_on_path(ctx, center, &label)
}

/// The object's AI module, if it has one.
fn ai_module_of(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
}

/// `OpenContain::orderAllPassengersToExit` with the command source the
/// script gives. The shared `ai_exit` is written for AI callers and marks
/// its orders AI, so the riders it has just ordered out are marked with the
/// script's source here.
fn order_passengers_out(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    let id = list.objects[container].id;
    crate::contain::order_all_passengers_to_exit(list, ctx, container, false)?;
    for rider in 0..list.objects.len() {
        if list.objects[rider].contained_by != Some(container) {
            continue;
        }
        let Some(module) = ai_module_of(list, rider) else {
            continue;
        };
        let ModuleState::Ai(state) = &mut list.objects[rider].modules[module].state else {
            continue;
        };
        if state.machine.as_ref().is_some_and(|machine| {
            matches!(machine.state, crate::module::AiStateId::Exit { goal } if goal == id)
        }) {
            state.last_command_source = CommandSource::Script;
        }
    }
    Ok(())
}

/// `AIUpdateInterface::privateEvacuate`: a subdued container keeps its
/// riders, and each rider with an AI is told to leave through its own AI
/// exit order.
fn evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    if list.objects[container].disabled_mask & (1 << DISABLED_SUBDUED) != 0 {
        return Ok(());
    }
    order_passengers_out(list, ctx, container)
}

/// `AIUpdateInterface::privateExit` with no object: out of whatever
/// contains the unit. `aiExit` uses the rider's own container when the
/// command names none, and the script's command source becomes the last
/// command source of the exit state.
fn exit_contained(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    unit: usize,
    module: usize,
) -> io::Result<()> {
    if list.objects[unit].effectively_dead {
        return Ok(());
    }
    let Some(goal) = list.objects[unit].contained_by else {
        return Ok(());
    };
    if list.objects[goal].disabled_mask & (1 << DISABLED_SUBDUED) != 0 {
        return Ok(());
    }
    let container = list.objects[goal].id;
    crate::ai::deliver::ai_exit_from(
        list,
        ctx,
        unit,
        module,
        CommandSource::Script,
        Some(container),
    )?;
    Ok(())
}

/// `AIGroup::groupEvacuate`: an airborne aircraft drops its riders where it
/// arrives, everyone else evacuates now, and a structure without an AI
/// module orders its passengers out directly.
fn group_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
) -> io::Result<()> {
    for member in ctx.teams.teams[team].members.clone() {
        let Some(module) = ai_module_of(list, member) else {
            if crate::game_logic::is_kind_of(
                &ctx.things.templates[list.objects[member].template],
                "STRUCTURE",
            ) {
                order_passengers_out(list, ctx, member)?;
            }
            continue;
        };
        let aircraft = crate::game_logic::is_kind_of(
            &ctx.things.templates[list.objects[member].template],
            "AIRCRAFT",
        ) && list.objects[member].status & crate::ai::OBJECT_STATUS_AIRBORNE_TARGET
            != 0;
        if aircraft {
            let pos = list.objects[member].position;
            let layer = crate::ai::highest_layer_for_destination(list, ctx, pos)?;
            let destination = [
                pos[0],
                pos[1],
                crate::ai::clipped_layer_height(
                    &list.bridges,
                    &list.pathfinder,
                    ctx,
                    pos[0],
                    pos[1],
                    layer,
                )?,
            ];
            crate::ai::evacuate::ai_move_to_and_evacuate(
                list,
                ctx,
                member,
                module,
                destination,
                false,
                CommandSource::Script,
            )?;
        } else if crate::ai::evacuate::evacuate_command_passes(
            list,
            ctx,
            member,
            module,
            CommandSource::Script,
        )? {
            evacuate(list, ctx, member)?;
        }
    }
    Ok(())
}

/// `ScriptActions::doNamedSetUnmanned`: disabled, deselected for every
/// player, and gone to the neutral team so that it looks abandoned
/// (`reference/ea-ScriptActions.cpp:3613-3618`). `doTeamSetUnmanned` reaches
/// the same sequence per member (`ScriptActions.cpp:3642-3647`).
pub fn set_unmanned(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    crate::properties::set_disabled(list, object, DISABLED_UNMANNED, ctx);
    crate::dispatch::selection::deselect_object_from_all_players(list, ctx, object);
    if let Some(neutral) = ctx.players.players[0].default_team {
        crate::capture::set_team(list, ctx, object, neutral)?;
    }
    Ok(())
}

/// `changeObjectPanelFlagForSingleObject`; the names are exact.
fn change_object_panel_flag(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    flag: &[u8],
    value: bool,
) {
    use crate::properties::*;
    match flag {
        b"Enabled" => set_script_status(list, object, OBJECT_STATUS_SCRIPT_DISABLED, !value, ctx),
        b"Powered" => set_script_status(list, object, OBJECT_STATUS_SCRIPT_UNPOWERED, !value, ctx),
        b"Indestructible" => crate::body::set_indestructible(list, ctx, object, value),
        b"Unsellable" => {
            set_script_status(list, object, OBJECT_STATUS_SCRIPT_UNSELLABLE, value, ctx)
        }
        b"Selectable" => {
            let o = &mut list.objects[object];
            let thing = &ctx.things.templates[o.template];
            let selectable = crate::game_logic::is_kind_of(thing, "ALWAYS_SELECTABLE")
                || (o.is_selectable && o.status & (1 << 4) == 0 && !o.effectively_dead);
            if selectable != value {
                o.is_selectable = value;
            }
        }
        b"AI Recruitable" => {
            if let Some(module) = ai_module_of(list, object) {
                crate::ai::ai_mut(list, object, module).is_recruitable = value;
            }
        }
        b"Player Targetable" => {
            set_script_status(list, object, OBJECT_STATUS_SCRIPT_TARGETABLE, value, ctx);
        }
        _ => {}
    }
}

/// `Player::transferAssetsFromThat`: every object but its beacons joins the
/// default team, and the money follows.
/// `aiEnter` of a named unit, whose locomotors go back to normal first.
fn enter_with_normal_locomotors(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    unit: usize,
    goal: usize,
) -> io::Result<()> {
    if let Some(module) = ai_module_of(list, unit) {
        crate::spawn::choose_locomotor_set(list, ctx, unit, module, LOCOMOTORSET_NORMAL);
        crate::ai::moving::ai_enter(list, ctx, unit, module, goal, CommandSource::Script)?;
    }
    Ok(())
}

/// `doLoadAllTransports`: the team's other members are shared out among its
/// transports, largest first, and told to walk in.
pub fn do_load_all_transports(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
) -> io::Result<()> {
    let mut units = Vec::new();
    let mut transports = Vec::new();
    for &member in &ctx.teams.teams[team].members {
        if crate::game_logic::is_kind_of(
            &ctx.things.templates[list.objects[member].template],
            "TRANSPORT",
        ) {
            if crate::contain::has_contain(list, ctx, member) {
                transports.push((member, crate::contain::get_contain_max(list, ctx, member)?));
            }
        } else {
            units.push((
                member,
                crate::contain::get_transport_slot_count(list, ctx, member),
            ));
        }
    }
    for (unit, transport) in crate::partition_solver::solve(&units, &transports) {
        enter_with_normal_locomotors(list, ctx, unit, transport)?;
    }
    Ok(())
}

/// `AIGroup::groupEnter`: each member with an AI, its locomotors unchanged.
fn group_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    goal: usize,
) -> io::Result<()> {
    for member in crate::ai::group::team_group(list, ctx, team) {
        if let Some(module) = ai_module_of(list, member) {
            crate::ai::moving::ai_enter(list, ctx, member, module, goal, CommandSource::Script)?;
        }
    }
    Ok(())
}

/// `ContainModuleInterface::getContainedItemsList` for one container: a
/// transport's, garrison's or (redirected) overlord's own list, a tunnel's
/// or cave's shared tracker, and for the containers that keep no list of
/// their own here, the objects naming it as their container in entry order.
/// This mirrors `ai::group`'s rider list, which is private to that module.
fn contained_riders(list: &ObjectList, ctx: &NewObjectContext<'_>, container: usize) -> Vec<usize> {
    let o = &list.objects[container];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    if let Some(module) = o.modules.iter().find(|m| match m.kind {
        ModuleKind::Behavior(i) => nuggets[i].name.ends_with(b"Contain"),
        _ => false,
    }) {
        match &module.state {
            ModuleState::Overlord(contain) => {
                // `OverlordContain::getRedirectedContain`: a portable structure
                // turns redirection on, and its own contain answers for the
                // overlord if it has one.
                if contain.redirection_activated {
                    if let Some(&first) = contain.contained.first() {
                        if crate::contain::has_contain(list, ctx, first) {
                            return contained_riders(list, ctx, first);
                        }
                    }
                }
                return contain.contained.clone();
            }
            ModuleState::Transport(contain) => return contain.contained.clone(),
            ModuleState::Garrison(state) => return state.contain.contained.clone(),
            _ => {}
        }
    }
    // `TunnelContain::getContainedItemsList` and `CaveContain`'s override use
    // the shared tracker, not the contain module's own list.
    if crate::contain::has_tunnel_contain(list, ctx, container) {
        if let Some(index) = o.modules.iter().find_map(|m| match &m.state {
            ModuleState::Cave(cave) => Some(cave.cave_index),
            _ => None,
        }) {
            return usize::try_from(index)
                .ok()
                .and_then(|index| list.cave_trackers.get(index))
                .and_then(Option::as_ref)
                .map_or_else(Vec::new, |tracker| tracker.contained.clone());
        }
        let player = crate::upgrade::controlling_player(list, ctx, container);
        return ctx.players.players[player]
            .tunnel_system
            .as_ref()
            .map_or_else(Vec::new, |tracker| tracker.contained.clone());
    }
    // `OpenContain::m_containList`'s push order, which only the object's
    // containment frame and index still record.
    let mut riders: Vec<(u32, usize)> = list
        .riders_of(container)
        .into_iter()
        .map(|rider| (list.objects[rider].contained_by_frame, rider))
        .collect();
    riders.sort_unstable_by_key(|&(frame, rider)| (frame, rider));
    riders.into_iter().map(|(_, rider)| rider).collect()
}

/// `AIUpdateInterface::privateEvacuate(FALSE, CMD_FROM_SCRIPT)`: a subdued
/// container keeps its riders, and each rider with an AI is told to leave.
/// `aiExit` names the rider's own container as the goal, so the script's
/// container and command source are set afterwards; that is also what a
/// shared tunnel's riders need when the named tunnel is not the one they
/// entered by.
fn evacuate_by_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    if list.objects[object].disabled_mask & (1 << DISABLED_SUBDUED) != 0 {
        return Ok(());
    }
    let goal = list.objects[object].id;
    for rider in contained_riders(list, ctx, object) {
        if list.objects[rider].effectively_dead {
            continue;
        }
        let Some(module) = ai_module_of(list, rider) else {
            continue;
        };
        crate::ai::deliver::ai_exit_from(
            list,
            ctx,
            rider,
            module,
            CommandSource::Script,
            Some(goal),
        )?;
        let ModuleState::Ai(ai) = &mut list.objects[rider].modules[module].state else {
            continue;
        };
        let Some(machine) = ai.machine.as_mut() else {
            continue;
        };
        if !matches!(machine.state, AiStateId::Exit { .. }) {
            continue;
        }
        machine.state = AiStateId::Exit { goal };
        ai.last_command_source = CommandSource::Script;
    }
    Ok(())
}

/// The check of `doTeamGarrisonSpecificBuilding` and
/// `doUnitGarrisonSpecificBuilding`, which bind as written: a structure no one
/// has just entered, or anything the player has just entered.
fn may_garrison(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    building: usize,
    player: usize,
) -> bool {
    if !crate::contain::has_contain(list, ctx, building) {
        return false;
    }
    let thing = &ctx.things.templates[list.objects[building].template];
    let entered = crate::contain::player_entered_mask(list, building);
    (crate::game_logic::is_kind_of(thing, "STRUCTURE") && entered == 0) || entered == 1 << player
}

/// `ActionManager::canPlayerGarrison`.
fn can_player_garrison(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    target: usize,
) -> bool {
    let o = &list.objects[target];
    if o.effectively_dead
        || !crate::game_logic::is_kind_of(&ctx.things.templates[o.template], "STRUCTURE")
        || !matches!(
            crate::contain::contain_module_data(list, ctx, target),
            Some(ModuleData::GarrisonContain(_))
        )
    {
        return false;
    }
    if player == crate::upgrade::controlling_player(list, ctx, target) {
        return true;
    }
    let owner = crate::upgrade::controlling_player(list, ctx, target);
    let players = &ctx.players.players[player];
    let relation = players
        .team_relations
        .get(&o.team)
        .or_else(|| players.relations.get(&owner));
    matches!(relation, None | Some(crate::player::Relationship::Neutral))
        && crate::contain::contain_count(list, ctx, target) == 0
}

/// `iterateObjectsInRange` to `REALLY_FAR` from the unit's center,
/// `FROM_CENTER_3D`, `ITER_SORTED_NEAR_TO_FAR`
/// (`ScriptActions.cpp:3418,3552`), of what is on or off the map as it is,
/// and passes the filter.
fn buildings_near(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    unit: usize,
    filter: impl Fn(&ObjectList, &NewObjectContext<'_>, usize) -> bool,
) -> io::Result<Vec<usize>> {
    const REALLY_FAR: f32 = 100000.0 * 10.0;
    let off_map = list.objects[unit].off_map;
    let position = list.objects[unit].position;
    crate::partition::objects_near_to_far_by_center_3d(list, position, REALLY_FAR, |other| {
        Ok(other != unit && filter(list, ctx, other) && list.objects[other].off_map == off_map)
    })
}

fn transfer_assets(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    dest: usize,
) -> io::Result<()> {
    let Some(team) = ctx.players.players[dest].default_team else {
        return Ok(());
    };
    let beacon = ctx.players.players[source].template.and_then(|t| {
        ctx.things
            .find_index(&ctx.player_templates.templates[t].beacon_template)
    });
    let mut objects = Vec::new();
    for &proto in &ctx.players.players[source].team_prototypes {
        for &t in &ctx.teams.prototypes[proto].instances {
            objects.extend_from_slice(&ctx.teams.teams[t].members);
        }
    }
    for object in objects {
        let template = list.objects[object].template;
        if beacon.is_none_or(|b| !crate::contain::is_equivalent_to(ctx, template, b)) {
            crate::capture::set_team(list, ctx, object, team)?;
        }
    }
    let money = std::mem::take(&mut ctx.players.players[source].money);
    let p = &mut ctx.players.players[dest];
    p.money = p.money.wrapping_add(money);
    Ok(())
}

/// `setCloseEnoughDist` on the current locomotor, if the distance is usable;
/// false without an AI or a locomotor.
fn set_stopping_distance(list: &mut ObjectList, object: usize, distance: f32) -> bool {
    let Some(module) = ai_module_of(list, object) else {
        return false;
    };
    let ai = crate::ai::ai_mut(list, object, module);
    let Some(current) = ai.current_locomotor else {
        return false;
    };
    if distance >= 0.5 {
        ai.locomotor_set.locomotors[current].close_enough_dist = distance;
    }
    true
}

fn set_attitude(list: &mut ObjectList, object: usize, attitude: i32) {
    if let Some(module) = ai_module_of(list, object) {
        if let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state {
            ai.attitude = attitude;
        }
    }
}

/// `doMergeTeamIntoTeam`: the members move, front first, the upgrades
/// their new player allows follow, and the emptied team is deleted.
fn merge_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    dest: usize,
) -> io::Result<()> {
    for member in ctx.teams.teams[source].members.clone() {
        crate::capture::set_team(list, ctx, member, dest)?;
        crate::upgrade::update_upgrade_modules(list, member, ctx)?;
    }
    delete_team(list, ctx, source, false)?;
    ctx.teams.teams[dest].set_active();
    Ok(())
}

/// `aiFollowWaypointPath` with the normal locomotor set a script asks for.
fn follow_waypoints(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    way: usize,
    choose_normal: bool,
) -> io::Result<()> {
    if let Some(module) = ai_module_of(list, object) {
        if choose_normal {
            crate::spawn::choose_locomotor_set(list, ctx, object, module, LOCOMOTORSET_NORMAL);
        }
        crate::ai::moving::ai_follow_waypoint_path(
            list,
            ctx,
            object,
            module,
            way,
            CommandSource::Script,
        )?;
    }
    Ok(())
}

/// `REALLY_FAR` in ScriptActions.cpp: `100000 * MAP_XY_FACTOR`.
const REALLY_FAR: f32 = 100000.0 * 10.0;

/// `ScriptEngine::getObjectTypes`: the list by that name, or none. Unlike
/// the conditions' `objectTypesFromParam`, an unknown name is not taken as
/// a one-thing list: the original returns NULL.
fn object_type_list(list: &ObjectList, name: &[u8]) -> Option<Vec<Vec<u8>>> {
    if name.is_empty() {
        return None;
    }
    let engine = list.scripts.as_ref().expect("the script engine");
    engine.object_type_lists.get(name).cloned()
}

/// `getClosestObject` from `from` with the three filters these moves use:
/// `PartitionFilterThing(template, true)`, `PartitionFilterPolygonTrigger`
/// and `PartitionFilterSameMapStatus`, measured `FROM_CENTER_2D`.
fn closest_in_trigger(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    status_source: usize,
    trigger: usize,
    template: usize,
) -> io::Result<Option<usize>> {
    let Some(terrain) = ctx.terrain else {
        return Ok(None);
    };
    let Some(area) = terrain.polygon_triggers.get(trigger) else {
        return Ok(None);
    };
    let off_map = list.objects[status_source].off_map;
    crate::partition::closest_object_to_position(list, from, REALLY_FAR, |other| {
        let o = &list.objects[other];
        Ok(o.off_map == off_map
            && crate::contain::is_equivalent_to(ctx, template, o.template)
            && area.point_in_trigger([o.position[0] as i32, o.position[1] as i32]))
    })
}

/// The search in `doMoveUnitTowardsNearest` and `doMoveTeamTowardsNearest`:
/// a template by name first, else the named `ObjectTypes` list, taking the
/// nearest object of each type in list order and keeping the strictly
/// closer one. `None` is either a template with no match (the callers stop)
/// or a list with no match (the callers give the AI a null goal).
fn nearest_target(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    status_source: usize,
    trigger: usize,
    object_type: &[u8],
) -> io::Result<Option<usize>> {
    if let Some(template) = ctx.things.find_index(object_type) {
        return closest_in_trigger(list, ctx, from, status_source, trigger, template);
    }
    let Some(types) = object_type_list(list, object_type) else {
        return Ok(None);
    };
    let mut best = None;
    let mut closest_dist_sqr = 0.0f32;
    for name in types {
        let Some(template) = ctx.things.find_index(&name) else {
            continue;
        };
        let Some(found) = closest_in_trigger(list, ctx, from, status_source, trigger, template)?
        else {
            continue;
        };
        let p = list.objects[found].position;
        let (dx, dy) = (p[0] - from[0], p[1] - from[1]);
        let dist_sqr = dx * dx + dy * dy;
        if best.is_none() || dist_sqr < closest_dist_sqr {
            best = Some(found);
            closest_dist_sqr = dist_sqr;
        }
    }
    Ok(best)
}

/// `AIGroup::getSpecialPowerSourceObject` or `getCommandButtonSourceObject`:
/// the first member of the group that has the button's power module, or
/// whose command set has a button of the button's command type.
fn command_button_source_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    group: &[usize],
    button: usize,
) -> Option<usize> {
    let b = &ctx.commands.buttons[button];
    if let Some(power) = b.special_power.as_deref() {
        return group.iter().copied().find(|&member| {
            (0..list.objects[member].modules.len()).any(|module| {
                crate::upgrade::module_data(list, ctx, member, module)
                    .and_then(ModuleData::special_power_module)
                    .is_some_and(|data| data.special_power.as_deref() == Some(power))
            })
        });
    }
    let command = b.command;
    group.iter().copied().find(|&member| {
        crate::command_button::command_buttons_of(list, ctx, member)
            .into_iter()
            .any(|button| ctx.commands.buttons[button].command == command)
    })
}

/// `Player::getRelationship(team)`: the player's override for the team, then
/// for the team's controlling player, else neutral.
fn player_team_relationship(
    ctx: &NewObjectContext<'_>,
    player: usize,
    team: usize,
) -> Relationship {
    let player_data = &ctx.players.players[player];
    if let Some(&relationship) = player_data.team_relations.get(&team) {
        return relationship;
    }
    let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    player_data
        .relations
        .get(&owner)
        .copied()
        .unwrap_or(Relationship::Neutral)
}

/// `PartitionFilterPlayerAffiliation` with `ALLOW_ENEMIES | ALLOW_NEUTRAL`
/// and `match`: enemies and neutrals pass; an ally passes only when it is
/// the asking player's own, as the filter's final same-player check does.
fn player_affiliation_allowed(ctx: &NewObjectContext<'_>, player: usize, team: usize) -> bool {
    match player_team_relationship(ctx, player, team) {
        Relationship::Enemies | Relationship::Neutral => true,
        Relationship::Allies => {
            ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner == player
        }
    }
}

/// `AIGroup::getCenter`: the average of the members with an AI that are not
/// held. When no member has an AI, it averages every non-held member, as
/// the original's fallback for a team of structures does.
fn team_center(list: &ObjectList, group: &[usize]) -> [f32; 3] {
    fn add(center: &mut [f32; 3], count: &mut usize, position: [f32; 3]) {
        for (sum, value) in center.iter_mut().zip(position) {
            *sum += value;
        }
        *count += 1;
    }

    let mut center = [0.0; 3];
    let mut count = 0;
    for &member in group {
        if list.objects[member].disabled_mask & (1 << DISABLED_HELD) != 0
            || ai_module_of(list, member).is_none()
        {
            continue;
        }
        add(&mut center, &mut count, list.objects[member].position);
    }
    if count == 0 {
        for &member in group {
            if list.objects[member].disabled_mask & (1 << DISABLED_HELD) != 0 {
                continue;
            }
            add(&mut center, &mut count, list.objects[member].position);
        }
    }
    center.map(|value| value / count as f32)
}

/// A candidate of `doTeamUseCommandButtonOnNearestObjectType`: the player's
/// enemy or neutral, on the source object's map status, whose template is
/// the named one. `PartitionFilterValidCommandButtonTarget` is not
/// reproduced: its `isValidToUseOn` needs the unported
/// `ActionManager::canDoSpecialPowerAtObject`, and the pinned check rejects
/// every weapon, stop and enter button anyway because those have no special
/// power template. `do_command_button_at_object` rechecks a weapon button's
/// relationship options after the search.
fn command_button_target_allowed(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    off_map: bool,
    template: usize,
    other: usize,
) -> bool {
    let o = &list.objects[other];
    o.off_map == off_map
        && player_affiliation_allowed(ctx, player, o.team)
        && crate::contain::is_equivalent_to(ctx, template, o.template)
}

/// The template branch of `doTeamUseCommandButtonOnNearestObjectType`: the
/// closest object of the template, or none. The original returns before
/// issuing the button when this branch finds nothing.
fn nearest_template_target(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    player: usize,
    off_map: bool,
    template: usize,
) -> io::Result<Option<usize>> {
    crate::partition::closest_object_to_position(list, from, REALLY_FAR, |other| {
        Ok(command_button_target_allowed(
            list, ctx, player, off_map, template, other,
        ))
    })
}

/// The `ObjectTypes` fallback of `doTeamUseCommandButtonOnNearestObjectType`:
/// the nearest object of each named type in list order, keeping the strictly
/// closer one. `None` is passed on to the group as the original's null
/// target, so the caller must still issue the button.
fn nearest_object_type_target(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    player: usize,
    off_map: bool,
    types: &[Vec<u8>],
) -> io::Result<Option<usize>> {
    let mut best = None;
    let mut closest_dist_sqr = 0.0f32;
    for name in types {
        let Some(template) = ctx.things.find_index(name) else {
            continue;
        };
        let Some(found) =
            crate::partition::closest_object_to_position(list, from, REALLY_FAR, |other| {
                Ok(command_button_target_allowed(
                    list, ctx, player, off_map, template, other,
                ))
            })?
        else {
            continue;
        };
        let p = list.objects[found].position;
        let (dx, dy) = (p[0] - from[0], p[1] - from[1]);
        let dist_sqr = dx * dx + dy * dy;
        if best.is_none() || dist_sqr < closest_dist_sqr {
            best = Some(found);
            closest_dist_sqr = dist_sqr;
        }
    }
    Ok(best)
}

/// `AIGroup::groupDoCommandButtonAtObject` with the fallback's null target:
/// `Object::doCommandButtonAtObject` idles for `STOP`; the other object-target
/// cases either do nothing without an object or need one (the special-power,
/// combat-drop and enter paths pass it on).
fn command_button_at_no_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    button: usize,
) -> io::Result<()> {
    if GUI_COMMAND_NAMES[ctx.commands.buttons[button].command] != "STOP" {
        return Ok(());
    }
    for &member in group {
        crate::command_button::do_command_button(list, ctx, member, button, CommandSource::Script)?;
    }
    Ok(())
}

/// `chooseLocomotorSet(LOCOMOTORSET_NORMAL)` and then `aiMoveToObject`;
/// with no object the original passes NULL, which clears the machine and
/// moves to the cleared goal position, `[0, 0, 0]`.
fn move_to_nearest_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: Option<usize>,
) -> io::Result<()> {
    crate::spawn::choose_locomotor_set(list, ctx, object, module, LOCOMOTORSET_NORMAL);
    match target {
        Some(target) => crate::ai::moving::ai_move_to_object(
            list,
            ctx,
            object,
            module,
            target,
            CommandSource::Script,
        ),
        None => crate::ai::moving::ai_move_to_position(
            list,
            ctx,
            object,
            module,
            [0.0; 3],
            CommandSource::Script,
        ),
    }
}

/// `createUnitOnTeamAt` and `doCreateObject`: a living object of the name
/// is left alone; the team by name, else a new one; a name is the object's.
fn create_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    thing: &[u8],
    team_name: &[u8],
) -> io::Result<Option<usize>> {
    let old = unit_named(list, name);
    if old.is_some_and(|old| !list.objects[old].effectively_dead) {
        return Ok(None);
    }
    let team = match team_named(list, ctx, team_name) {
        Some(team) => Some(team),
        None => ctx.teams.create_team(team_name, ctx.name_keys),
    };
    let (Some(team), Some(template)) = (team, ctx.things.find_index(thing)) else {
        return Ok(None);
    };
    let made = new_object(list, ctx, template, Some(team), 0)?;
    if !name.is_empty() {
        list.objects[made].name = name.to_vec();
        crate::script_engine::name_new_object(list, made);
    }
    Ok(Some(made))
}

/// `AudioManager::addAudioEvent`'s logic random draws for a logical
/// sound: none for an empty name, `NoSound` or an unknown event.
fn play_logical_audio(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) {
    if name.is_empty() || name == b"NoSound" {
        return;
    }
    let Some(table) = engine(list).logical_audio.clone() else {
        return;
    };
    for &hi in table.get(name).map_or(&[][..], Vec::as_slice) {
        ctx.random.inclusive_i32(0, hi);
    }
}

/// `ScriptActions::executeAction`.
pub(crate) fn execute_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    a: &ScriptAction,
) -> io::Result<()> {
    let p = &a.parameters;
    if crate::trace::wants_scripts(ctx.frame) {
        let name = ACTION_TEMPLATES
            .get(a.action_type as usize)
            .map_or("?", |template| template.0);
        let params: Vec<String> = p
            .iter()
            .map(|p| {
                if p.string.is_empty() {
                    format!("{}/{}", p.int, p.real)
                } else {
                    String::from_utf8_lossy(&p.string).into_owned()
                }
            })
            .collect();
        eprintln!("T {} 0 script {name} {params:?}", ctx.frame);
    }
    match a.action_type {
        // `doPlaySoundEffect`, `doPlaySoundEffectAt` (a known waypoint),
        // `doSoundPlayFromNamed` (a known unit) and `doSpeechPlay`: a
        // logical sound, whose `addAudioEvent` draws from the logic random
        // stream; the playing is the client's.
        action::PLAY_SOUND_EFFECT
        | action::PLAY_SOUND_EFFECT_AT
        | action::SOUND_PLAY_NAMED
        | action::SPEECH_PLAY => {
            let played = match a.action_type {
                action::PLAY_SOUND_EFFECT_AT => waypoint_location(ctx, &p[1].string).is_some(),
                action::SOUND_PLAY_NAMED => {
                    crate::script_engine::unit_named(list, &p[1].string).is_some()
                }
                _ => true,
            };
            if played {
                play_logical_audio(list, ctx, &p[0].string);
            }
            if let Some(actions) = &mut engine(list).client_actions {
                actions.push(a.clone());
            }
            Ok(())
        }
        action::MAP_REVEAL_ALL_PERM | action::MAP_REVEAL_ALL_UNDO_PERM => {
            for player in player_or_humans(list, ctx, &p[0].string) {
                if a.action_type == action::MAP_REVEAL_ALL_PERM {
                    list.partition.reveal_map_for_player_permanently(player);
                } else {
                    let count = ctx.players.player_count;
                    list.partition
                        .undo_reveal_map_for_player_permanently(player, count);
                }
            }
            Ok(())
        }
        action::MAP_REVEAL_ALL => {
            for player in player_or_humans(list, ctx, &p[0].string) {
                list.partition.reveal_map_for_player(player);
            }
            Ok(())
        }
        action::MAP_SHROUD_ALL => {
            for player in player_or_humans(list, ctx, &p[0].string) {
                let count = ctx.players.player_count;
                list.partition.shroud_map_for_player(player, count);
            }
            Ok(())
        }
        action::MAP_REVEAL_AT_WAYPOINT => {
            pulse_at_waypoint(list, ctx, a, true);
            Ok(())
        }
        action::MAP_SHROUD_AT_WAYPOINT => {
            pulse_at_waypoint(list, ctx, a, false);
            Ok(())
        }
        action::MAP_REVEAL_PERMANENTLY_AT_WAYPOINT => {
            // `doRevealMapAtWaypointPermanent(waypoint, radius, player,
            // lookName)` (`ScriptActions.cpp:6015, 7435-7437`): the look is
            // named by the last parameter.
            let name = &p[3].string;
            let e = engine(list);
            if !e.named_reveals.iter().any(|reveal| reveal.name == *name) {
                e.named_reveals.push(crate::script_engine::NamedReveal {
                    name: name.clone(),
                    waypoint: p[0].string.clone(),
                    radius: p[1].real,
                    player: p[2].string.clone(),
                });
            }
            named_reveal(list, ctx, name, true);
            Ok(())
        }
        action::MAP_UNDO_REVEAL_PERMANENTLY_AT_WAYPOINT => {
            let name = &p[0].string;
            named_reveal(list, ctx, name, false);
            engine(list).named_reveals.retain(|reveal| reveal.name != *name);
            Ok(())
        }
        action::MAP_SWITCH_BORDER => {
            // doBorderSwitch: the observer's permanent reveal is undone
            // around the switch and made again on the new cells, whether
            // or not the boundary changes
            // (`reference/ea-ScriptActions.cpp:4929-4960`).
            let key = ctx.name_keys.name_to_key(b"ReplayObserver");
            let observer = ctx.players.find_player_with_name_key(key);
            if let Some(observer) = observer {
                let count = ctx.players.player_count;
                list.partition
                    .undo_reveal_map_for_player_permanently(observer, count);
            }
            crate::partition::set_active_boundary(list, ctx, p[0].int);
            if let Some(observer) = observer {
                list.partition.reveal_map_for_player_permanently(observer);
            }
            Ok(())
        }
        action::PLAYER_SCIENCE_AVAILABILITY => {
            // setScienceAvailability; the names ignore case.
            let player = player_named(list, ctx, &p[0].string);
            let kind = [&b"Available"[..], b"Disabled", b"Hidden"]
                .iter()
                .position(|name| name.eq_ignore_ascii_case(&p[2].string));
            if let (Some(player), Some(kind), false) = (player, kind, p[1].string.is_empty()) {
                let science = ctx.name_keys.name_to_key(&p[1].string);
                let player = &mut ctx.players.players[player];
                if let Some(at) = player.sciences_disabled.iter().position(|&s| s == science) {
                    player.sciences_disabled.remove(at);
                } else if let Some(at) = player.sciences_hidden.iter().position(|&s| s == science) {
                    player.sciences_hidden.remove(at);
                }
                match kind {
                    1 => player.sciences_disabled.push(science),
                    2 => player.sciences_hidden.push(science),
                    _ => {}
                }
            }
            Ok(())
        }
        action::COMMANDBAR_REMOVE_BUTTON_OBJECTTYPE => {
            // doRemoveCommandBarButton: the button's slot in the type's set.
            let Some(template) = ctx.things.find_index(&p[1].string) else {
                return Ok(());
            };
            let name = ctx.things.templates[template].command_set.clone();
            let Some(set) = ctx.commands.find_set(&name) else {
                return Ok(());
            };
            let slot = ctx.commands.sets[set].buttons.iter().position(|b| {
                b.is_some_and(|b| ctx.commands.buttons[b].name == p[0].string)
            });
            if let Some(slot) = slot {
                list.control_bar_overrides.insert((name, slot), None);
            }
            Ok(())
        }
        action::COMMANDBAR_ADD_BUTTON_OBJECTTYPE_SLOT => {
            // doAddCommandBarButton: the slot counts from one.
            let Some(template) = ctx.things.find_index(&p[1].string) else {
                return Ok(());
            };
            let slot = p[2].int - 1;
            if !(0..12).contains(&slot) {
                return Ok(());
            }
            let button = ctx.commands.buttons.iter().position(|b| b.name == p[0].string);
            if button.is_some() {
                let name = ctx.things.templates[template].command_set.clone();
                list.control_bar_overrides.insert((name, slot as usize), button);
            }
            Ok(())
        }
        action::NAMED_FIRE_SPECIAL_POWER_AT_WAYPOINT => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                if let Some(pos) = waypoint_location(ctx, &p[2].string) {
                    crate::special_power::do_special_power_at_location(
                        list,
                        ctx,
                        unit,
                        &p[1].string,
                        pos,
                    )?;
                }
            }
            Ok(())
        }
        action::NAMED_FIRE_SPECIAL_POWER_AT_NAMED => {
            // doNamedFireSpecialPowerAtNamed: the unit and target are looked
            // up before the power template, and all three must exist
            // (`reference/ea-ScriptActions.cpp:4239-4254`).
            let (Some(unit), Some(target)) =
                (unit_named(list, &p[0].string), unit_named(list, &p[2].string))
            else {
                return Ok(());
            };
            if ctx.special_powers.find(&p[1].string).is_some() {
                crate::special_power::do_special_power_at_object(
                    list,
                    ctx,
                    unit,
                    &p[1].string,
                    target,
                )?;
            }
            Ok(())
        }
        action::NAMED_STOP_SPECIAL_POWER_COUNTDOWN | action::NAMED_START_SPECIAL_POWER_COUNTDOWN => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                let stop = a.action_type == action::NAMED_STOP_SPECIAL_POWER_COUNTDOWN;
                crate::special_power::pause_countdown_for_script(
                    list,
                    ctx,
                    unit,
                    &p[1].string,
                    stop,
                )?;
            }
            Ok(())
        }
        action::NAMED_SET_SPECIAL_POWER_COUNTDOWN | action::NAMED_ADD_SPECIAL_POWER_COUNTDOWN => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                let add = a.action_type == action::NAMED_ADD_SPECIAL_POWER_COUNTDOWN;
                let frames = LOGICFRAMES_PER_SECOND as i32 * p[2].int;
                crate::special_power::change_ready_frame_for_script(
                    list,
                    ctx,
                    unit,
                    &p[1].string,
                    frames,
                    add,
                );
            }
            Ok(())
        }
        action::SET_ATTACK_PRIORITY_THING => {
            // setPriorityThing: a list stops at its first unknown type, and
            // only a known type makes the set.
            let priority = p[2].int;
            let types = engine(list)
                .object_type_lists
                .get(&p[1].string)
                .cloned()
                .unwrap_or_else(|| vec![p[1].string.clone()]);
            for name in types {
                let Some(template) = ctx.things.find_index(&name) else {
                    return Ok(());
                };
                let Some(info) = engine(list).find_or_add_attack_info(&p[0].string) else {
                    return Ok(());
                };
                info.priorities.insert(template, priority);
            }
            Ok(())
        }
        action::SET_ATTACK_PRIORITY_KIND_OF => {
            let Some(info) = engine(list).find_or_add_attack_info(&p[0].string) else {
                return Ok(());
            };
            for (template, thing) in ctx.things.templates.iter().enumerate() {
                if u32::try_from(p[1].int).is_ok_and(|kind| thing.kind_of & (1u128 << kind) != 0) {
                    info.priorities.insert(template, p[2].int);
                }
            }
            Ok(())
        }
        action::SET_DEFAULT_ATTACK_PRIORITY => {
            if let Some(info) = engine(list).find_or_add_attack_info(&p[0].string) {
                info.default_priority = p[1].int;
            }
            Ok(())
        }
        action::NAMED_APPLY_ATTACK_PRIORITY_SET => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                let info = engine(list).attack_info_named(&p[1].string);
                if let Some(module) = ai_module_of(list, unit) {
                    crate::ai::ai_mut(list, unit, module).attack_info = Some(info);
                }
            }
            Ok(())
        }
        action::TEAM_APPLY_ATTACK_PRIORITY_SET => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            let info = engine(list).attack_info_named(&p[1].string);
            if info != 0 {
                let proto = ctx.teams.teams[team].prototype;
                ctx.teams.prototypes[proto].attack_priority_name = p[1].string.clone();
            }
            for member in ctx.teams.teams[team].members.clone() {
                if let Some(module) = ai_module_of(list, member) {
                    crate::ai::ai_mut(list, member, module).attack_info = Some(info);
                }
            }
            Ok(())
        }
        action::CHOOSE_VICTIM_ALWAYS_USES_NORMAL => {
            engine(list).choose_victim_always_uses_normal = p[0].int != 0;
            Ok(())
        }
        action::TECHTREE_MODIFY_BUILDABILITY_OBJECT => {
            if let Some(template) = ctx.things.find_index(&p[0].string) {
                list.buildable_overrides.insert(template, p[1].int as u8);
            }
            Ok(())
        }
        action::NAMED_SET_REPULSOR => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                crate::body::set_repulsor_status(list, ctx, unit, p[1].int != 0);
            }
            Ok(())
        }
        action::SET_STOPPING_DISTANCE => {
            // doSetStoppingDistance: the first member without a locomotor
            // stops it, even for a distance too short to use.
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                for member in ctx.teams.teams[team].members.clone() {
                    if !set_stopping_distance(list, member, p[1].real) {
                        return Ok(());
                    }
                }
            }
            Ok(())
        }
        action::NAMED_SET_STOPPING_DISTANCE => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                set_stopping_distance(list, unit, p[1].real);
            }
            Ok(())
        }
        action::SET_TRAIN_HELD => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                for m in &mut list.objects[unit].modules {
                    if let ModuleState::Railroad(train) = &mut m.state {
                        train.held = p[1].int != 0;
                        break;
                    }
                }
            }
            Ok(())
        }
        action::IDLE_ALL_UNITS => {
            // doIdleAllPlayerUnits with no name: every human's units but its
            // structures are told to move where they are, which stops them.
            for player in 0..ctx.players.player_count {
                if ctx.players.players[player].player_type != PlayerType::Human {
                    continue;
                }
                for proto in ctx.players.players[player].team_prototypes.clone() {
                    for team in ctx.teams.prototypes[proto].instances.clone() {
                        for member in ctx.teams.teams[team].members.clone() {
                            let thing = &ctx.things.templates[list.objects[member].template];
                            if crate::game_logic::is_kind_of(thing, "STRUCTURE") {
                                continue;
                            }
                            if let Some(module) = ai_module_of(list, member) {
                                let here = list.objects[member].position;
                                crate::ai::moving::ai_move_to_position(
                                    list,
                                    ctx,
                                    member,
                                    module,
                                    here,
                                    CommandSource::Script,
                                )?;
                            }
                        }
                    }
                }
            }
            Ok(())
        }
        action::RESUME_SUPPLY_TRUCKING => {
            // doResumeSupplyTruckingForIdleUnits is dispatched with an empty
            // player name, so every human player's teams are visited:
            // `Player::setUnitsShouldIdleOrResume(false)`.
            for player in 0..ctx.players.player_count {
                if ctx.players.players[player].player_type != PlayerType::Human {
                    continue;
                }
                for proto in ctx.players.players[player].team_prototypes.clone() {
                    for team in ctx.teams.prototypes[proto].instances.clone() {
                        for member in ctx.teams.teams[team].members.clone() {
                            let thing = &ctx.things.templates[list.objects[member].template];
                            if crate::game_logic::is_kind_of(thing, "STRUCTURE") {
                                continue;
                            }
                            let Some(module) = ai_module_of(list, member) else {
                                continue;
                            };
                            let ModuleState::Ai(ai) =
                                &mut list.objects[member].modules[module].state
                            else {
                                unreachable!("an AI module");
                            };
                            if ai.is_idle() && ai.supply_truck.is_some() {
                                ai.force_wanting = true;
                            }
                        }
                    }
                }
            }
            Ok(())
        }
        action::VICTORY | action::DEFEAT => {
            // doVictory and doDefeat: the windows are the client's.
            let e = engine(list);
            e.victorious = Some(a.action_type == action::VICTORY);
            e.end_game_timer = crate::script_engine::FRAMES_TO_SHOW_WIN_LOSE_MESSAGE;
            Ok(())
        }
        action::LOCALDEFEAT => {
            // doLocalDefeat: the local defeat window, its close timer and
            // the shown flag are the client's; the campaign result is the
            // logic-visible part. Unlike DEFEAT, the game keeps running.
            engine(list).victorious = Some(false);
            Ok(())
        }
        action::FREEZE_TIME => {
            engine(list).freeze_by_script = true;
            Ok(())
        }
        action::UNFREEZE_TIME => {
            engine(list).freeze_by_script = false;
            Ok(())
        }
        action::WATER_CHANGE_HEIGHT => {
            // doWaterChangeHeight: an unnamed or non-water area does
            // nothing. The pathfinder is forced to recalculate and a rise
            // damages what it puts underwater.
            let water = ctx
                .terrain
                .and_then(|terrain| terrain.water_handle_by_name(&p[0].string));
            if let Some(water) = water {
                crate::terrain::set_water_height(list, ctx, water, p[1].real, 999_999.9, true)?;
            }
            Ok(())
        }
        action::WATER_CHANGE_HEIGHT_OVER_TIME => {
            // doWaterChangeHeightOverTime. TerrainLogic::update advances it
            // once a frame after the scripts.
            let water = ctx
                .terrain
                .and_then(|terrain| terrain.water_handle_by_name(&p[0].string));
            if let Some(water) = water {
                if let Some(terrain) = ctx.terrain {
                    terrain.change_water_height_over_time(water, p[1].real, p[2].real, p[3].real);
                }
            }
            Ok(())
        }
        action::NAMED_ENTER_NAMED => {
            let unit = unit_named(list, &p[0].string);
            let goal = unit_named(list, &p[1].string);
            if let (Some(unit), Some(goal)) = (unit, goal) {
                // doNamedEnterNamed leaves the unit's group first.
                if ai_module_of(list, unit).is_some() {
                    list.leave_ai_group(unit);
                }
                enter_with_normal_locomotors(list, ctx, unit, goal)?;
            }
            Ok(())
        }
        action::TEAM_ENTER_NAMED => {
            let team = team_named(list, ctx, &p[0].string);
            let goal = unit_named(list, &p[1].string);
            if let (Some(team), Some(goal)) = (team, goal) {
                list.create_team_ai_group(ctx, team);
                group_enter(list, ctx, team, goal)?;
            }
            Ok(())
        }
        action::NAMED_EXIT_ALL => {
            // `doNamedExitAll`: the transport leaves its group first.
            if let Some(transport) = unit_named(list, &p[0].string) {
                if let Some(module) = ai_module_of(list, transport) {
                    list.leave_ai_group(transport);
                    crate::spawn::choose_locomotor_set(
                        list,
                        ctx,
                        transport,
                        module,
                        LOCOMOTORSET_NORMAL,
                    );
                    // `aiEvacuate(FALSE, CMD_FROM_SCRIPT)` goes through
                    // `aiDoCommand`: a Chinook in the air lands first and
                    // keeps the order (`ChinookAIUpdate.cpp:1313-1325`).
                    if crate::ai::evacuate::evacuate_command_passes(
                        list,
                        ctx,
                        transport,
                        module,
                        CommandSource::Script,
                    )? {
                        evacuate(list, ctx, transport)?;
                    }
                }
            }
            Ok(())
        }
        action::TEAM_EXIT_ALL => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                list.create_team_ai_group(ctx, team);
                group_evacuate(list, ctx, team)?;
            }
            Ok(())
        }
        action::TEAM_EXIT_ALL_BUILDINGS => {
            // `doTeamExitAllBuildings`: every member with an AI leaves what
            // contains it, by the AI exit state.
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                for member in ctx.teams.teams[team].members.clone() {
                    if let Some(module) = ai_module_of(list, member) {
                        crate::spawn::choose_locomotor_set(
                            list,
                            ctx,
                            member,
                            module,
                            LOCOMOTORSET_NORMAL,
                        );
                        exit_contained(list, ctx, member, module)?;
                    }
                }
            }
            Ok(())
        }
        action::NAMED_EXIT_BUILDING => {
            // `doUnitExitBuilding`, which is `doNamedExitAll`'s exit without
            // the evacuation.
            if let Some(unit) = unit_named(list, &p[0].string) {
                if let Some(module) = ai_module_of(list, unit) {
                    crate::spawn::choose_locomotor_set(
                        list,
                        ctx,
                        unit,
                        module,
                        LOCOMOTORSET_NORMAL,
                    );
                    exit_contained(list, ctx, unit, module)?;
                }
            }
            Ok(())
        }
        action::PLAYER_EXIT_ALL_BUILDINGS => {
            // `doPlayerExitAllBuildings` calls `Player::ungarrisonAllUnits`:
            // structures only, so transports stay loaded.
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                for proto in ctx.players.players[player].team_prototypes.clone() {
                    for team in ctx.teams.prototypes[proto].instances.clone() {
                        for member in ctx.teams.teams[team].members.clone() {
                            if ai_module_of(list, member).is_none() {
                                continue;
                            }
                            if crate::game_logic::is_kind_of(
                                &ctx.things.templates[list.objects[member].template],
                                "STRUCTURE",
                            ) {
                                evacuate(list, ctx, member)?;
                            }
                        }
                    }
                }
            }
            Ok(())
        }
        action::SET_CAVE_INDEX => {
            if let Some(cave) = unit_named(list, &p[0].string) {
                crate::contain::try_to_set_cave_index(list, ctx, cave, p[1].int)?;
            }
            Ok(())
        }
        action::TEAM_HUNT_WITH_COMMAND_BUTTON => {
            let team = team_named(list, ctx, &p[0].string);
            let button = ctx.commands.find_button(&p[1].string);
            if let (Some(team), Some(button)) = (team, button) {
                crate::command_button::team_hunt_with_command_button(list, ctx, team, button)?;
            }
            Ok(())
        }
        action::TEAM_LOAD_TRANSPORTS => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                do_load_all_transports(list, ctx, team)?;
            }
            Ok(())
        }
        action::NAMED_GARRISON_SPECIFIC_BUILDING => {
            let unit = unit_named(list, &p[0].string);
            let building = unit_named(list, &p[1].string);
            if let (Some(unit), Some(building)) = (unit, building) {
                let player = crate::upgrade::controlling_player(list, ctx, unit);
                if may_garrison(list, ctx, building, player) {
                    enter_with_normal_locomotors(list, ctx, unit, building)?;
                }
            }
            Ok(())
        }
        action::TEAM_GARRISON_SPECIFIC_BUILDING => {
            let team = team_named(list, ctx, &p[0].string);
            let building = unit_named(list, &p[1].string);
            if let (Some(team), Some(building)) = (team, building) {
                let player = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
                if may_garrison(list, ctx, building, player) {
                    list.create_team_ai_group(ctx, team);
                    group_enter(list, ctx, team, building)?;
                }
            }
            Ok(())
        }
        action::EXIT_SPECIFIC_BUILDING => {
            // doExitSpecificBuilding: structures only. With an AI it
            // evacuates through the riders' AIExitState, without one it
            // empties the container at once.
            let Some(building) = unit_named(list, &p[0].string) else {
                return Ok(());
            };
            if !crate::game_logic::is_kind_of(
                &ctx.things.templates[list.objects[building].template],
                "STRUCTURE",
            ) {
                return Ok(());
            }
            if let Some(module) = ai_module_of(list, building) {
                crate::spawn::choose_locomotor_set(
                    list,
                    ctx,
                    building,
                    module,
                    LOCOMOTORSET_NORMAL,
                );
                if list.objects[building].effectively_dead {
                    return Ok(());
                }
                evacuate_by_script(list, ctx, building)
            } else {
                // `ContainModuleInterface::removeAllContained(FALSE)` of
                // whichever contain the structure has, tunnel and heal
                // included.
                crate::contain::evacuate_all(list, ctx, &[building])
            }
        }
        action::NAMED_GARRISON_NEAREST_BUILDING => {
            let Some(unit) = unit_named(list, &p[0].string) else {
                return Ok(());
            };
            if ai_module_of(list, unit).is_none() {
                return Ok(());
            }
            let hacker = crate::game_logic::is_kind_of(
                &ctx.things.templates[list.objects[unit].template],
                "MONEY_HACKER",
            );
            let player = crate::upgrade::controlling_player(list, ctx, unit);
            let buildings = buildings_near(list, ctx, unit, |list, ctx, other| {
                let thing = &ctx.things.templates[list.objects[other].template];
                crate::game_logic::is_kind_of(thing, "STRUCTURE")
                    && crate::game_logic::is_kind_of(thing, "FS_INTERNET_CENTER") == hacker
            })?;
            for building in buildings {
                if !crate::contain::has_contain(list, ctx, building) {
                    continue;
                }
                let entered = crate::contain::player_entered_mask(list, building);
                if entered == 0 || entered == 1 << player {
                    enter_with_normal_locomotors(list, ctx, unit, building)?;
                    break;
                }
            }
            Ok(())
        }
        action::TEAM_GARRISON_NEAREST_BUILDING => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            let members = ctx.teams.teams[team].members.clone();
            let Some(&leader) = members.first() else {
                return Ok(());
            };
            let player = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
            let hacker = crate::game_logic::is_kind_of(
                &ctx.things.templates[list.objects[leader].template],
                "MONEY_HACKER",
            );
            let buildings = buildings_near(list, ctx, leader, |list, ctx, other| {
                if hacker {
                    let thing = &ctx.things.templates[list.objects[other].template];
                    crate::game_logic::is_kind_of(thing, "FS_INTERNET_CENTER")
                } else {
                    can_player_garrison(list, ctx, player, other)
                }
            })?;
            let mut next = members.into_iter();
            for building in buildings {
                let Ok(max) = crate::contain::get_contain_max(list, ctx, building) else {
                    continue;
                };
                let mut slots = max - crate::contain::contain_count(list, ctx, building) as i32;
                while slots > 0 {
                    let Some(member) = next.next() else {
                        return Ok(());
                    };
                    let thing = &ctx.things.templates[list.objects[member].template];
                    if crate::game_logic::is_kind_of(thing, "INFANTRY")
                        && !crate::game_logic::is_kind_of(thing, "NO_GARRISON")
                    {
                        if let Some(module) = ai_module_of(list, member) {
                            crate::ai::moving::ai_enter(
                                list,
                                ctx,
                                member,
                                module,
                                building,
                                CommandSource::Script,
                            )?;
                            slots -= 1;
                        }
                    }
                }
            }
            Ok(())
        }
        action::NAMED_GUARD => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                if let Some(module) = ai_module_of(list, unit) {
                    list.leave_ai_group(unit);
                    crate::spawn::choose_locomotor_set(
                        list,
                        ctx,
                        unit,
                        module,
                        LOCOMOTORSET_NORMAL,
                    );
                    let target = GuardTarget::Position(list.objects[unit].position);
                    crate::ai::guard::ai_guard(
                        list,
                        ctx,
                        unit,
                        module,
                        target,
                        GuardMode::Normal,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::TEAM_GUARD_IN_TUNNEL_NETWORK => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            for member in ctx.teams.teams[team].members.clone() {
                if let Some(module) = ai_module_of(list, member) {
                    crate::ai::tunnel_guard::ai_guard_tunnel_network(
                        list,
                        ctx,
                        member,
                        module,
                        GuardMode::Normal,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::TEAM_GUARD => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            for member in ctx.teams.teams[team].members.clone() {
                if let Some(module) = ai_module_of(list, member) {
                    let target = GuardTarget::Position(list.objects[member].position);
                    crate::ai::guard::ai_guard(
                        list,
                        ctx,
                        member,
                        module,
                        target,
                        GuardMode::Normal,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::TEAM_GUARD_SUPPLY_CENTER => {
            // doGuardSupplyCenter: the team's controlling player guards the
            // supply source it was attacked at, else the supply center its
            // AI finds for the minimum supply value
            // (`reference/ea-ScriptActions.cpp:6241-6252`).
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            let Some(supplies) = p.get(1) else {
                return Ok(());
            };
            let player = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
            let skirmish = match ctx.players.players[player].ai.as_ref() {
                Some(ai) => ai.kind == AiKind::Skirmish,
                None => return Ok(()),
            };
            // `AIPlayer::guardSupplyCenter` resets the scan frame, so the
            // attack check runs now (`reference/ea-AIPlayer.cpp:891-925`).
            let (attacked, attacked_id) = {
                let p = &mut ctx.players.players[player];
                p.supply_source_attack_check_frame = 0;
                let attacked =
                    p.is_supply_source_attacked(list, ctx.teams, ctx.things, ctx.frame);
                (attacked, p.attacked_supply_center)
            };
            let warehouse = if attacked {
                list.find(attacked_id)
            } else {
                None
            };
            let warehouse = match warehouse {
                Some(warehouse) => Some(warehouse),
                None => {
                    let enemy = if skirmish {
                        crate::ai_player::get_ai_enemy(list, ctx, player)
                    } else {
                        None
                    };
                    crate::ai_player::find_supply_center(
                        list, ctx, player, supplies.int, enemy,
                    )?
                }
            };
            let Some(warehouse) = warehouse else {
                return Ok(());
            };
            // `AIPlayer::guardSupplyCenter` creates a group right after the
            // warehouse is found and keeps it
            // (`reference/.../AIPlayer.cpp:903-910`).
            list.create_team_ai_group(ctx, team);
            let Some(enemy) = skirmish_enemy_player(list, ctx) else {
                return Ok(());
            };
            let (lo, hi) = crate::ai_player::player_structure_bounds(list, ctx, enemy);
            let mut location = list.objects[warehouse].position;
            let mut offset = [
                location[0] - (lo[0] + hi[0]) * 0.5,
                location[1] - (lo[1] + hi[1]) * 0.5,
                0.0,
            ];
            offset = crate::terrain::normalize(offset);
            let radius = crate::minefield::bounding_circle_radius(
                &ctx.things.templates[list.objects[warehouse].template].geometry,
            ) * 0.8;
            location[0] -= offset[0] * radius;
            location[1] -= offset[1] * radius;
            for member in crate::ai::group::team_group(list, ctx, team) {
                if let Some(module) = ai_module_of(list, member) {
                    crate::ai::guard::ai_guard(
                        list,
                        ctx,
                        member,
                        module,
                        GuardTarget::Position(location),
                        GuardMode::Normal,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::TEAM_GUARD_POSITION | action::TEAM_GUARD_OBJECT | action::TEAM_GUARD_AREA => {
            let target = match a.action_type {
                action::TEAM_GUARD_POSITION => ctx
                    .terrain
                    .and_then(|t| {
                        t.waypoints
                            .iter()
                            .find(|w| w.name == p[1].string)
                            .map(|w| w.location)
                    })
                    .map(GuardTarget::Position),
                action::TEAM_GUARD_OBJECT => {
                    unit_named(list, &p[1].string).map(|u| GuardTarget::Object(list.objects[u].id))
                }
                _ => crate::script_conditions::trigger_named(list, ctx, &p[1].string)
                    .map(GuardTarget::Area),
            };
            let team = team_named(list, ctx, &p[0].string);
            if let (Some(team), Some(target)) = (team, target) {
                list.create_team_ai_group(ctx, team);
                for member in crate::ai::group::team_group(list, ctx, team) {
                    if let Some(module) = ai_module_of(list, member) {
                        crate::ai::guard::ai_guard(
                            list,
                            ctx,
                            member,
                            module,
                            target,
                            GuardMode::Normal,
                            CommandSource::Script,
                        )?;
                    }
                }
            }
            Ok(())
        }
        action::NAMED_HUNT => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                if let Some(module) = ai_module_of(list, unit) {
                    crate::spawn::choose_locomotor_set(
                        list,
                        ctx,
                        unit,
                        module,
                        LOCOMOTORSET_NORMAL,
                    );
                    crate::ai::hunt::ai_hunt(list, ctx, unit, module, CommandSource::Script)?;
                }
            }
            Ok(())
        }
        action::TEAM_HUNT => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            list.create_team_ai_group(ctx, team);
            for member in crate::ai::group::team_group(list, ctx, team) {
                if let Some(module) = ai_module_of(list, member) {
                    crate::ai::hunt::ai_hunt(list, ctx, member, module, CommandSource::Script)?;
                }
            }
            Ok(())
        }
        action::PLAYER_HUNT => {
            // Player::setUnitsShouldHunt: all but harvesters, dozers and the
            // like. Its most valuable location is found and not used.
            let Some(player) = player_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            ctx.players.players[player].units_should_hunt = true;
            for proto in ctx.players.players[player].team_prototypes.clone() {
                for team in ctx.teams.prototypes[proto].instances.clone() {
                    for member in ctx.teams.teams[team].members.clone() {
                        let thing = &ctx.things.templates[list.objects[member].template];
                        if ["DOZER", "HARVESTER", "IGNORES_SELECT_ALL"]
                            .iter()
                            .any(|kind| crate::game_logic::is_kind_of(thing, kind))
                        {
                            continue;
                        }
                        // It leaves its group before the AI is looked up.
                        list.leave_ai_group(member);
                        if let Some(module) = ai_module_of(list, member) {
                            crate::ai::hunt::ai_hunt(
                                list,
                                ctx,
                                member,
                                module,
                                CommandSource::Script,
                            )?;
                        }
                    }
                }
            }
            Ok(())
        }
        action::PLAYER_SELL_EVERYTHING => {
            // doPlayerSellEverything (`reference/ea-ScriptActions.cpp:
            // 2189-2197`).
            let Some(side) = p.first() else {
                return Ok(());
            };
            if let Some(player) = player_named(list, ctx, &side.string) {
                crate::sell::sell_everything_under_the_sun(list, ctx, player)?;
            }
            Ok(())
        }
        action::NAMED_ATTACK_AREA => {
            let unit = unit_named(list, &p[0].string);
            let area = crate::script_conditions::trigger_named(list, ctx, &p[1].string);
            if let (Some(unit), Some(area)) = (unit, area) {
                if let Some(module) = ai_module_of(list, unit) {
                    list.leave_ai_group(unit);
                    crate::spawn::choose_locomotor_set(
                        list,
                        ctx,
                        unit,
                        module,
                        LOCOMOTORSET_NORMAL,
                    );
                    crate::ai::hunt::ai_attack_area(
                        list,
                        ctx,
                        unit,
                        module,
                        area,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::TEAM_ATTACK_AREA => {
            let team = team_named(list, ctx, &p[0].string);
            let area = crate::script_conditions::trigger_named(list, ctx, &p[1].string);
            if let (Some(team), Some(area)) = (team, area) {
                list.create_team_ai_group(ctx, team);
                for member in crate::ai::group::team_group(list, ctx, team) {
                    if let Some(module) = ai_module_of(list, member) {
                        crate::ai::hunt::ai_attack_area(
                            list,
                            ctx,
                            member,
                            module,
                            area,
                            CommandSource::Script,
                        )?;
                    }
                }
            }
            Ok(())
        }
        action::NAMED_STOP => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                crate::ai_player::ai_idle_from(list, ctx, unit, CommandSource::Script)?;
            }
            Ok(())
        }
        action::MOVE_NAMED_UNIT_TO => {
            // doNamedMoveToWaypoint; no waypoint queue is kept to clear.
            if let (Some(unit), Some(destination)) = (
                unit_named(list, &p[0].string),
                waypoint_location(ctx, &p[1].string),
            ) {
                if let Some(module) = ai_module_of(list, unit) {
                    list.leave_ai_group(unit);
                    crate::spawn::choose_locomotor_set(
                        list,
                        ctx,
                        unit,
                        module,
                        LOCOMOTORSET_NORMAL,
                    );
                    crate::ai::moving::ai_move_to_position(
                        list,
                        ctx,
                        unit,
                        module,
                        destination,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::UNIT_MOVE_TOWARDS_NEAREST_OBJECT_TYPE
        | action::TEAM_MOVE_TOWARDS_NEAREST_OBJECT_TYPE => {
            let unit_variant = a.action_type == action::UNIT_MOVE_TOWARDS_NEAREST_OBJECT_TYPE;
            let object_type = &p[1].string;
            if unit_variant {
                let Some(unit) = unit_named(list, &p[0].string) else {
                    return Ok(());
                };
                let Some(module) = ai_module_of(list, unit) else {
                    return Ok(());
                };
                let Some(trigger) =
                    crate::script_conditions::trigger_named(list, ctx, &p[2].string)
                else {
                    return Ok(());
                };
                let is_template = ctx.things.find_index(object_type).is_some();
                let target = nearest_target(
                    list,
                    ctx,
                    list.objects[unit].position,
                    unit,
                    trigger,
                    object_type,
                )?;
                if is_template && target.is_none() {
                    return Ok(());
                }
                move_to_nearest_target(list, ctx, unit, module, target)?;
            } else {
                let Some(team) = team_named(list, ctx, &p[0].string) else {
                    return Ok(());
                };
                let Some(trigger) =
                    crate::script_conditions::trigger_named(list, ctx, &p[2].string)
                else {
                    return Ok(());
                };
                let Some(team_obj) = ctx.teams.teams[team]
                    .members
                    .iter()
                    .copied()
                    .find(|&member| ai_module_of(list, member).is_some())
                else {
                    return Ok(());
                };
                let Some(first) = ctx.teams.teams[team].members.first().copied() else {
                    return Ok(());
                };
                let is_template = ctx.things.find_index(object_type).is_some();
                let target = nearest_target(
                    list,
                    ctx,
                    list.objects[first].position,
                    team_obj,
                    trigger,
                    object_type,
                )?;
                if is_template && target.is_none() {
                    return Ok(());
                }
                for member in ctx.teams.teams[team].members.clone() {
                    let Some(module) = ai_module_of(list, member) else {
                        return Ok(());
                    };
                    move_to_nearest_target(list, ctx, member, module, target)?;
                }
            }
            Ok(())
        }
        action::NAMED_FACE_NAMED
        | action::NAMED_FACE_WAYPOINT
        | action::TEAM_FACE_NAMED
        | action::TEAM_FACE_WAYPOINT => {
            // doNamedFaceNamed and the like; no waypoint queue is kept to
            // clear. Each unit with an AI leaves its group.
            let units = match a.action_type {
                action::NAMED_FACE_NAMED | action::NAMED_FACE_WAYPOINT => {
                    unit_named(list, &p[0].string).into_iter().collect()
                }
                _ => team_named(list, ctx, &p[0].string)
                    .map_or(Vec::new(), |team| ctx.teams.teams[team].members.clone()),
            };
            let faces_object = matches!(
                a.action_type,
                action::NAMED_FACE_NAMED | action::TEAM_FACE_NAMED
            );
            let (target, pos) = if faces_object {
                match unit_named(list, &p[1].string) {
                    Some(t) => (Some(t), [0.0; 3]),
                    None => return Ok(()),
                }
            } else {
                match waypoint_location(ctx, &p[1].string) {
                    Some(pos) => (None, pos),
                    None => return Ok(()),
                }
            };
            for unit in units {
                if let Some(module) = ai_module_of(list, unit) {
                    list.leave_ai_group(unit);
                    crate::spawn::choose_locomotor_set(
                        list,
                        ctx,
                        unit,
                        module,
                        LOCOMOTORSET_NORMAL,
                    );
                    crate::ai::face::ai_face_command(
                        list,
                        ctx,
                        unit,
                        module,
                        target,
                        pos,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::NAMED_ATTACK_NAMED => {
            // doNamedAttack: aiForceAttackObject. The force only reaches a
            // turret's own choice of target, which is not ported.
            let attacker = unit_named(list, &p[0].string);
            let victim = unit_named(list, &p[1].string);
            if let (Some(attacker), Some(victim)) = (attacker, victim) {
                if let Some(module) = ai_module_of(list, attacker) {
                    list.leave_ai_group(attacker);
                    crate::spawn::choose_locomotor_set(
                        list,
                        ctx,
                        attacker,
                        module,
                        LOCOMOTORSET_NORMAL,
                    );
                    crate::ai::attack::ai_attack_object_with_max_shots(
                        list,
                        ctx,
                        attacker,
                        module,
                        victim,
                        NO_MAX_SHOTS_LIMIT,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::UNIT_AFFECT_OBJECT_PANEL_FLAGS => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                change_object_panel_flag(list, ctx, unit, &p[1].string, p[2].int != 0);
            }
            Ok(())
        }
        action::TEAM_AFFECT_OBJECT_PANEL_FLAGS => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                for member in ctx.teams.teams[team].members.clone() {
                    change_object_panel_flag(list, ctx, member, &p[1].string, p[2].int != 0);
                }
            }
            Ok(())
        }
        action::TEAM_AVAILABLE_FOR_RECRUITMENT => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                ctx.teams.teams[team].recruitable = Some(p[1].int != 0);
            }
            Ok(())
        }
        action::TEAM_COLLECT_NEARBY_FOR_TEAM => {
            // `doCollectNearbyForTeam` is only a DEBUG_CRASH in the
            // original; in release it does nothing.
            Ok(())
        }
        action::TEAM_INCREASE_PRIORITY | action::TEAM_DECREASE_PRIORITY => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                let proto = ctx.teams.teams[team].prototype;
                let template = &mut ctx.teams.prototypes[proto].template;
                if a.action_type == action::TEAM_INCREASE_PRIORITY {
                    template.production_priority +=
                        template.production_priority_success_increase;
                } else {
                    template.production_priority -=
                        template.production_priority_failure_decrease;
                }
            }
            Ok(())
        }
        action::NAMED_TRANSFER_OWNERSHIP_PLAYER => {
            let unit = unit_named(list, &p[0].string);
            let player = player_named(list, ctx, &p[1].string);
            if let (Some(unit), Some(player)) = (unit, player) {
                if let Some(team) = ctx.players.players[player].default_team {
                    crate::capture::set_team(list, ctx, unit, team)?;
                    crate::upgrade::update_upgrade_modules(list, unit, ctx)?;
                }
            }
            Ok(())
        }
        action::TEAM_TRANSFER_TO_PLAYER => {
            // Team::setControllingPlayer: the team is not captured, it only
            // answers differently; its members look again as their player's.
            let team = team_named(list, ctx, &p[0].string);
            let player = player_named(list, ctx, &p[1].string);
            if let (Some(team), Some(player)) = (team, player) {
                let proto = ctx.teams.teams[team].prototype;
                let owner = ctx.teams.prototypes[proto].owner;
                ctx.players.players[owner]
                    .team_prototypes
                    .retain(|&t| t != proto);
                ctx.teams.prototypes[proto].owner = player;
                ctx.players.players[player].team_prototypes.push(proto);
                for member in ctx.teams.teams[team].members.clone() {
                    crate::partition::handle_partition_cell_maintenance(list, ctx, member);
                }
                for member in ctx.teams.teams[team].members.clone() {
                    crate::upgrade::update_upgrade_modules(list, member, ctx)?;
                }
            }
            Ok(())
        }
        action::PLAYER_TRANSFER_OWNERSHIP_PLAYER => {
            let source = player_named(list, ctx, &p[0].string);
            let dest = player_named(list, ctx, &p[1].string);
            if let (Some(source), Some(dest)) = (source, dest) {
                transfer_assets(list, ctx, source, dest)?;
            }
            Ok(())
        }
        action::PLAYER_KILL => {
            // Player::killPlayer: containers empty first, the player is dead
            // so OCLs make nothing useful, and its teams die. A computer in
            // a single player game stays alive for later.
            let Some(player) = player_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            for proto in ctx.players.players[player].team_prototypes.clone() {
                for team in ctx.teams.prototypes[proto].instances.clone() {
                    let members = ctx.teams.teams[team].members.clone();
                    crate::contain::evacuate_all(list, ctx, &members)?;
                }
            }
            ctx.players.players[player].is_player_dead = true;
            for proto in ctx.players.players[player].team_prototypes.clone() {
                for team in ctx.teams.prototypes[proto].instances.clone() {
                    kill_team(list, ctx, team)?;
                }
            }
            if ctx.players.players[player].player_type == PlayerType::Computer {
                ctx.players.players[player].is_player_dead = false;
            }
            Ok(())
        }
        action::TEAM_SET_UNMANNED_STATUS => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                for member in ctx.teams.teams[team].members.clone() {
                    set_unmanned(list, ctx, member)?;
                }
            }
            Ok(())
        }
        action::DELETE_ALL_UNMANNED => {
            for object in 0..list.objects.len() {
                if list.is_live(object)
                    && list.objects[object].disabled_mask & (1 << DISABLED_UNMANNED) != 0
                {
                    destroy_object(list, ctx, object)?;
                }
            }
            Ok(())
        }
        action::TEAM_EXECUTE_SEQUENTIAL_SCRIPT | action::TEAM_EXECUTE_SEQUENTIAL_SCRIPT_LOOPING => {
            // doTeamStartSequentialScript: the team idles so it may start.
            let times = if a.action_type == action::TEAM_EXECUTE_SEQUENTIAL_SCRIPT {
                0
            } else {
                p[2].int - 1
            };
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            let Some(script) = find_script_by_name(list, &p[1].string) else {
                return Ok(());
            };
            // `doTeamStartSequentialScript` creates a group and idles it
            // with `groupIdle`, slaves and riders included
            // (`ScriptActions.cpp:4783-4790` in the EA checkout).
            list.create_team_ai_group(ctx, team);
            let group = crate::ai::group::team_group(list, ctx, team);
            crate::ai::group::group_idle(list, ctx, &group, CommandSource::Script)?;
            append_sequential_script(
                list,
                &SequentialScript {
                    team: Some(team),
                    object: crate::object::INVALID_ID,
                    script,
                    current_instruction: -1,
                    times_to_loop: times,
                    frames_to_wait: -1,
                    dont_advance_instruction: false,
                    next: None,
                },
            );
            Ok(())
        }
        action::UNIT_EXECUTE_SEQUENTIAL_SCRIPT | action::UNIT_EXECUTE_SEQUENTIAL_SCRIPT_LOOPING => {
            let times = if a.action_type == action::UNIT_EXECUTE_SEQUENTIAL_SCRIPT {
                0
            } else {
                p[2].int - 1
            };
            let Some(unit) = unit_named(list, &p[0].string) else {
                return Ok(());
            };
            let Some(script) = find_script_by_name(list, &p[1].string) else {
                return Ok(());
            };
            let object = list.objects[unit].id;
            append_sequential_script(
                list,
                &SequentialScript {
                    team: None,
                    object,
                    script,
                    current_instruction: -1,
                    times_to_loop: times,
                    frames_to_wait: -1,
                    dont_advance_instruction: false,
                    next: None,
                },
            );
            Ok(())
        }
        action::TEAM_STOP_SEQUENTIAL_SCRIPT => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                notify_of_team_destruction(list, team);
            }
            Ok(())
        }
        action::UNIT_STOP_SEQUENTIAL_SCRIPT => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                remove_all_object_sequential_scripts(list, unit);
            }
            Ok(())
        }
        action::UNIT_GUARD_FOR_FRAMECOUNT => {
            // EA's action table sends this to `doUnitGuardForFramecount`: guard
            // where the unit stands, then hold the sequential script for the
            // given frames.
            if let Some(unit) = unit_named(list, &p[0].string) {
                if let Some(module) = ai_module_of(list, unit) {
                    crate::spawn::choose_locomotor_set(
                        list,
                        ctx,
                        unit,
                        module,
                        LOCOMOTORSET_NORMAL,
                    );
                    let target = GuardTarget::Position(list.objects[unit].position);
                    crate::ai::guard::ai_guard(
                        list,
                        ctx,
                        unit,
                        module,
                        target,
                        GuardMode::Normal,
                        CommandSource::Script,
                    )?;
                    set_sequential_timer(list, Some(unit), None, p[1].int);
                }
            }
            Ok(())
        }
        action::UNIT_IDLE_FOR_FRAMECOUNT => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                if ai_module_of(list, unit).is_some() {
                    crate::ai_player::ai_idle_from(list, ctx, unit, CommandSource::Script)?;
                    set_sequential_timer(list, Some(unit), None, p[1].int);
                }
            }
            Ok(())
        }
        action::TEAM_GUARD_FOR_FRAMECOUNT | action::TEAM_IDLE_FOR_FRAMECOUNT => {
            // EA's action table sends both of these to
            // `doTeamIdleForFramecount`; `doTeamGuardForFramecount` exists but
            // is not dispatched.
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                // `doTeamIdleForFramecount` creates a group and idles it with
                // `groupIdle`, slaves and riders included
                // (`ScriptActions.cpp:4888-4897` in the EA checkout).
                list.create_team_ai_group(ctx, team);
                let group = crate::ai::group::team_group(list, ctx, team);
                crate::ai::group::group_idle(list, ctx, &group, CommandSource::Script)?;
                set_sequential_timer(list, None, Some(team), p[1].int);
            }
            Ok(())
        }
        action::TEAM_SPIN_FOR_FRAMECOUNT => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                set_sequential_timer(list, None, Some(team), p[1].int);
            }
            Ok(())
        }
        action::MOVE_TEAM_TO => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            // `doMoveToWaypoint` creates the group before looking up the
            // waypoint and keeps it (`reference/.../ScriptActions.cpp:417-438`).
            let group = list.create_team_ai_group(ctx, team);
            let Some(destination) = waypoint_location(ctx, &p[1].string) else {
                return Ok(());
            };
            let members = list.ai_group_members(group);
            crate::ai::group::group_move_to_position(
                list,
                ctx,
                &members,
                destination,
                CommandSource::Script,
            )?;
            list.recompute_ai_group_speed(ctx, group);
            Ok(())
        }
        action::NAMED_SET_UNMANNED_STATUS => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                set_unmanned(list, ctx, unit)?;
            }
            Ok(())
        }
        action::NAMED_SET_BOOBYTRAPPED => {
            if let Some(unit) = unit_named(list, &p[1].string) {
                crate::sticky_bomb::set_boobytrapped(list, ctx, &p[0].string, unit)?;
            }
            Ok(())
        }
        action::TEAM_SET_BOOBYTRAPPED => {
            if let Some(team) = team_named(list, ctx, &p[1].string) {
                for member in ctx.teams.teams[team].members.clone() {
                    crate::sticky_bomb::set_boobytrapped(list, ctx, &p[0].string, member)?;
                }
            }
            Ok(())
        }
        action::NAMED_SET_ATTITUDE => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                set_attitude(list, unit, p[1].int);
            }
            Ok(())
        }
        action::TEAM_SET_ATTITUDE => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                // `updateTeamSetAttitude` creates a group before setting it.
                list.create_team_ai_group(ctx, team);
                for member in ctx.teams.teams[team].members.clone() {
                    set_attitude(list, member, p[1].int);
                }
            }
            Ok(())
        }
        action::TEAM_SET_REPULSOR => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                for member in ctx.teams.teams[team].members.clone() {
                    crate::body::set_repulsor_status(list, ctx, member, p[1].int != 0);
                }
            }
            Ok(())
        }
        action::SET_BASE_CONSTRUCTION_SPEED => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                if let Some(ai) = ctx.players.players[player].ai.as_mut() {
                    ai.team_seconds = Some(p[1].int);
                }
            }
            Ok(())
        }
        action::TEAM_STOP | action::TEAM_STOP_AND_DISBAND => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            // `doTeamStop` creates a group and idles it with `groupIdle`
            // (`ScriptActions.cpp:4568-4576` in the EA checkout), which also
            // idles a spawner's slaves (`orderSlavesToGoIdle`) and the riders
            // of a member with no AI (`AIGroup.cpp:2051-2106`).
            list.create_team_ai_group(ctx, team);
            let group = crate::ai::group::team_group(list, ctx, team);
            crate::ai::group::group_idle(list, ctx, &group, CommandSource::Script)?;
            if a.action_type == action::TEAM_STOP_AND_DISBAND {
                for member in ctx.teams.teams[team].members.clone() {
                    if let Some(module) = ai_module_of(list, member) {
                        if let ModuleState::Ai(ai) = &mut list.objects[member].modules[module].state {
                            ai.is_recruitable = true;
                        }
                    }
                }
                let proto = ctx.teams.teams[team].prototype;
                let owner = ctx.teams.prototypes[proto].owner;
                if let Some(default) = ctx.players.players[owner].default_team {
                    merge_team(list, ctx, team, default)?;
                }
            }
            Ok(())
        }
        action::TEAM_MERGE_INTO_TEAM => {
            let source = team_named(list, ctx, &p[0].string);
            let dest = match team_named(list, ctx, &p[1].string) {
                Some(dest) => Some(dest),
                None => ctx.teams.find_team(&p[1].string, ctx.name_keys),
            };
            if let (Some(source), Some(dest)) = (source, dest) {
                merge_team(list, ctx, source, dest)?;
            }
            Ok(())
        }
        action::NAMED_FOLLOW_WAYPOINTS => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                let pos = list.objects[unit].position;
                if let Some(way) = closest_waypoint_on_path(ctx, pos, &p[1].string) {
                    // doNamedFollowWaypoints leaves the unit's group first.
                    if ai_module_of(list, unit).is_some() {
                        list.leave_ai_group(unit);
                    }
                    follow_waypoints(list, ctx, unit, way, true)?;
                }
            }
            Ok(())
        }
        action::TEAM_FOLLOW_WAYPOINTS => {
            // doTeamFollowWaypoints: from the waypoint nearest the team's
            // center, as a team only when the script says, which keeps its
            // formation and is not ported.
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            list.create_team_ai_group(ctx, team);
            let members = ctx.teams.teams[team].members.clone();
            if members.is_empty() {
                return Ok(());
            }
            let mut sum = [0.0f32; 3];
            for &member in &members {
                for (s, v) in sum.iter_mut().zip(list.objects[member].position) {
                    *s += v;
                }
            }
            let pos = sum.map(|v| v / members.len() as f32);
            let Some(way) = closest_waypoint_on_path(ctx, pos, &p[1].string) else {
                return Ok(());
            };
            let as_team = p[2].int != 0;
            for member in crate::ai::group::team_group(list, ctx, team) {
                if as_team {
                    if let Some(module) = ai_module_of(list, member) {
                        crate::ai::moving::ai_follow_waypoint_path_as_team(
                            list,
                            ctx,
                            member,
                            module,
                            way,
                            CommandSource::Script,
                        )?;
                    }
                } else {
                    follow_waypoints(list, ctx, member, way, false)?;
                }
            }
            Ok(())
        }
        action::SKIRMISH_FOLLOW_APPROACH_PATH => {
            // doTeamFollowSkirmishApproachPath: the current player checks
            // the path from the chosen waypoint for a broken bridge, taking
            // the team's first member, before the group follows it
            // (`reference/ea-ScriptActions.cpp:1720-1730`).
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            list.create_team_ai_group(ctx, team);
            let Some(way) = skirmish_approach_waypoint(list, ctx, team, &p[1].string) else {
                return Ok(());
            };
            let first_unit = ctx.teams.teams[team].members.first().copied();
            if let (Some(first_unit), Some(ai_player)) =
                (first_unit, player_named(list, ctx, b"<This Player>"))
            {
                // `Waypoint::getNext` walks the terrain's whole waypoint
                // list, not the path's links.
                let end = ctx
                    .terrain
                    .map_or(way, |terrain| terrain.waypoints.len());
                let waypoints: Vec<usize> = (way..end).collect();
                crate::ai::skirmish_build::check_bridges(
                    list,
                    ctx,
                    ai_player,
                    first_unit,
                    &waypoints,
                )?;
            }
            let as_team = p[2].int != 0;
            for member in crate::ai::group::team_group(list, ctx, team) {
                if as_team {
                    if let Some(module) = ai_module_of(list, member) {
                        crate::ai::moving::ai_follow_waypoint_path_as_team(
                            list,
                            ctx,
                            member,
                            module,
                            way,
                            CommandSource::Script,
                        )?;
                    }
                } else {
                    follow_waypoints(list, ctx, member, way, false)?;
                }
            }
            Ok(())
        }
        action::SKIRMISH_MOVE_TO_APPROACH_PATH => {
            // doTeamMoveToSkirmishApproachPath: the group goes to the
            // waypoint's own location, not a waypoint looked up by name.
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            // The original creates the group before the waypoint lookup
            // (`reference/.../ScriptActions.cpp:1750-1768`).
            let group = list.create_team_ai_group(ctx, team);
            let Some(way) = skirmish_approach_waypoint(list, ctx, team, &p[1].string) else {
                return Ok(());
            };
            let location = ctx
                .terrain
                .expect("a waypoint came from the terrain")
                .waypoints[way]
                .location;
            let members = list.ai_group_members(group);
            crate::ai::group::group_move_to_position(
                list,
                ctx,
                &members,
                location,
                CommandSource::Script,
            )?;
            list.recompute_ai_group_speed(ctx, group);
            Ok(())
        }
        action::SKIRMISH_BUILD_BUILDING => {
            // doBuildBuilding always acts on the current player, not a
            // parameter (`reference/ea-ScriptActions.cpp:1094-1101`).
            let Some(building) = p.first() else {
                return Ok(());
            };
            if let Some(player) = player_named(list, ctx, b"<This Player>") {
                crate::ai::skirmish_build::build_specific_ai_building(
                    list,
                    ctx,
                    player,
                    &building.string,
                )?;
            }
            Ok(())
        }
        action::AI_PLAYER_BUILD_SUPPLY_CENTER => {
            // doBuildSupplyCenter resolves the named player, then calls
            // `Player::buildBySupplies(cash, buildingType)`
            // (`reference/ea-ScriptActions.cpp:1106-1112`).
            let (Some(side), Some(building), Some(cash)) = (p.first(), p.get(1), p.get(2)) else {
                return Ok(());
            };
            if let Some(player) = player_named(list, ctx, &side.string) {
                crate::ai::supply_placement::build_by_supplies(
                    list,
                    ctx,
                    player,
                    cash.int,
                    &building.string,
                )?;
            }
            Ok(())
        }
        action::AI_PLAYER_BUILD_TYPE_NEAREST_TEAM => {
            // doBuildObjectNearestTeam resolves the player before the team
            // (`reference/ea-ScriptActions.cpp:1117-1125`).
            let (Some(side), Some(building), Some(team_name)) =
                (p.first(), p.get(1), p.get(2))
            else {
                return Ok(());
            };
            let player = player_named(list, ctx, &side.string);
            let team = team_named(list, ctx, &team_name.string);
            if let (Some(player), Some(team)) = (player, team) {
                crate::ai::supply_placement::build_specific_building_nearest_team(
                    list,
                    ctx,
                    player,
                    &building.string,
                    team,
                )?;
            }
            Ok(())
        }
        action::SKIRMISH_BUILD_BASE_DEFENSE_FRONT | action::SKIRMISH_BUILD_BASE_DEFENSE_FLANK => {
            // doBuildBaseDefense always acts on the current player
            // (`reference/ea-ScriptActions.cpp:1142-1150`).
            if let Some(player) = player_named(list, ctx, b"<This Player>") {
                crate::ai::base_defense::build_ai_base_defense(
                    list,
                    ctx,
                    player,
                    a.action_type == action::SKIRMISH_BUILD_BASE_DEFENSE_FLANK,
                )?;
            }
            Ok(())
        }
        action::SKIRMISH_BUILD_STRUCTURE_FRONT | action::SKIRMISH_BUILD_STRUCTURE_FLANK => {
            // doBuildBaseStructure always acts on the current player
            // (`reference/ea-ScriptActions.cpp:1155-1161`).
            let Some(building) = p.first() else {
                return Ok(());
            };
            if let Some(player) = player_named(list, ctx, b"<This Player>") {
                crate::ai::base_defense::build_ai_base_defense_structure(
                    list,
                    ctx,
                    player,
                    &building.string,
                    a.action_type == action::SKIRMISH_BUILD_STRUCTURE_FLANK,
                )?;
            }
            Ok(())
        }
        action::SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST => {
            // doSkirmishFireSpecialPowerAtMostCost(player, power)
            // (`reference/ea-ScriptActions.cpp:4166-4236`).
            let (Some(side), Some(power)) = (p.first(), p.get(1)) else {
                return Ok(());
            };
            if let Some(player) = player_named(list, ctx, &side.string) {
                crate::special_power::fire_special_power_at_most_cost(
                    list,
                    ctx,
                    player,
                    &power.string,
                )?;
            }
            Ok(())
        }
        action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL
        | action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_PARTIAL
        | action::TEAM_WAIT_FOR_NOT_CONTAINED_ALL
        | action::TEAM_WAIT_FOR_NOT_CONTAINED_PARTIAL => {
            // These are sequential-script waits handled by
            // `ScriptEngine::update`; the original's dispatch only
            // debug-crashes if one reaches `executeAction`
            // (`reference/ea-ScriptEngine.cpp:7980-7995`,
            // `reference/ea-ScriptActions.cpp:7348-7367`).
            Ok(())
        }
        action::NAMED_FOLLOW_WAYPOINTS_EXACT => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                let pos = list.objects[unit].position;
                if let Some(way) = closest_waypoint_on_path(ctx, pos, &p[1].string) {
                    if let Some(module) = ai_module_of(list, unit) {
                        list.leave_ai_group(unit);
                        crate::spawn::choose_locomotor_set(
                            list,
                            ctx,
                            unit,
                            module,
                            LOCOMOTORSET_NORMAL,
                        );
                        crate::ai::wander::ai_follow_waypoint_path_exact(
                            list,
                            ctx,
                            unit,
                            module,
                            way,
                            false,
                            CommandSource::Script,
                        )?;
                    }
                }
            }
            Ok(())
        }
        action::TEAM_FOLLOW_WAYPOINTS_EXACT => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            list.create_team_ai_group(ctx, team);
            let members = ctx.teams.teams[team].members.clone();
            if members.is_empty() {
                return Ok(());
            }
            let mut sum = [0.0f32; 3];
            for &member in &members {
                for (s, v) in sum.iter_mut().zip(list.objects[member].position) {
                    *s += v;
                }
            }
            let pos = sum.map(|v| v / members.len() as f32);
            let Some(way) = closest_waypoint_on_path(ctx, pos, &p[1].string) else {
                return Ok(());
            };
            let as_team = p[2].int != 0;
            for member in crate::ai::group::team_group(list, ctx, team) {
                if let Some(module) = ai_module_of(list, member) {
                    crate::ai::wander::ai_follow_waypoint_path_exact(
                        list,
                        ctx,
                        member,
                        module,
                        way,
                        as_team,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::NAMED_USE_COMMANDBUTTON_ABILITY => {
            let Some(unit) = unit_named(list, &p[0].string) else {
                return Ok(());
            };
            for button in crate::command_button::command_buttons_of(list, ctx, unit) {
                let name = &ctx.commands.buttons[button].name;
                if !name.is_empty() && *name == p[1].string {
                    crate::command_button::do_command_button(
                        list,
                        ctx,
                        unit,
                        button,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::NAMED_USE_COMMANDBUTTON_ABILITY_ON_NAMED => {
            let (Some(unit), Some(target)) =
                (unit_named(list, &p[0].string), unit_named(list, &p[2].string))
            else {
                return Ok(());
            };
            for button in crate::command_button::command_buttons_of(list, ctx, unit) {
                let name = &ctx.commands.buttons[button].name;
                if !name.is_empty() && *name == p[1].string {
                    crate::command_button::do_command_button_at_object(
                        list,
                        ctx,
                        unit,
                        button,
                        target,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH => {
            // doNamedUseCommandButtonAbilityUsingWaypointPath: the unit's
            // position chooses the closest waypoint on the path, then every
            // command-set button of that name is used at it
            // (`reference/ea-ScriptActions.cpp:4356-4394`).
            let Some(unit) = unit_named(list, &p[0].string) else {
                return Ok(());
            };
            let Some(way) = closest_waypoint_on_path(ctx, list.objects[unit].position, &p[2].string)
            else {
                return Ok(());
            };
            let can_use_waypoints = 1
                << COMMAND_OPTION_NAMES
                    .iter()
                    .position(|name| *name == "CAN_USE_WAYPOINTS")
                    .expect("the CAN_USE_WAYPOINTS option");
            for button in crate::command_button::command_buttons_of(list, ctx, unit) {
                let b = &ctx.commands.buttons[button];
                if b.name.is_empty() || b.name != p[1].string {
                    continue;
                }
                // `Object::doCommandButtonUsingWaypoints` DEBUG_CRASHes and
                // does nothing for a button that cannot use waypoints
                // (`reference/ea-Object.cpp:5761-5785`).
                if b.options & can_use_waypoints == 0 {
                    continue;
                }
                if GUI_COMMAND_NAMES[b.command] == "SPECIAL_POWER" {
                    if let Some(power) = b.special_power.as_deref() {
                        let options = b.options | crate::particle_uplink::COMMAND_FIRED_BY_SCRIPT;
                        crate::special_power::do_special_power_using_waypoints_with_options(
                            list, ctx, unit, power, way, options,
                        )?;
                    }
                }
            }
            Ok(())
        }
        action::TEAM_USE_COMMANDBUTTON_ABILITY => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            let Some(button) = ctx.commands.find_button(&p[1].string) else {
                return Ok(());
            };
            list.create_team_ai_group(ctx, team);
            for member in crate::ai::group::team_group(list, ctx, team) {
                crate::command_button::do_command_button(
                    list,
                    ctx,
                    member,
                    button,
                    CommandSource::Script,
                )?;
            }
            Ok(())
        }
        action::NAMED_USE_COMMANDBUTTON_ABILITY_AT_WAYPOINT => {
            let (Some(unit), Some(pos)) = (
                unit_named(list, &p[0].string),
                waypoint_location(ctx, &p[2].string),
            ) else {
                return Ok(());
            };
            for button in crate::command_button::command_buttons_of(list, ctx, unit) {
                let name = &ctx.commands.buttons[button].name;
                if !name.is_empty() && *name == p[1].string {
                    crate::command_button::do_command_button_at_position(
                        list,
                        ctx,
                        unit,
                        button,
                        pos,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::TEAM_USE_COMMANDBUTTON_ABILITY_ON_NAMED => {
            let (Some(team), Some(target), Some(button)) = (
                team_named(list, ctx, &p[0].string),
                unit_named(list, &p[2].string),
                ctx.commands.find_button(&p[1].string),
            ) else {
                return Ok(());
            };
            list.create_team_ai_group(ctx, team);
            for member in crate::ai::group::team_group(list, ctx, team) {
                crate::command_button::do_command_button_at_object(
                    list,
                    ctx,
                    member,
                    button,
                    target,
                    CommandSource::Script,
                )?;
            }
            Ok(())
        }
        action::TEAM_USE_COMMANDBUTTON_ABILITY_AT_WAYPOINT => {
            let (Some(team), Some(pos), Some(button)) = (
                team_named(list, ctx, &p[0].string),
                waypoint_location(ctx, &p[2].string),
                ctx.commands.find_button(&p[1].string),
            ) else {
                return Ok(());
            };
            list.create_team_ai_group(ctx, team);
            for member in crate::ai::group::team_group(list, ctx, team) {
                crate::command_button::do_command_button_at_position(
                    list,
                    ctx,
                    member,
                    button,
                    pos,
                    CommandSource::Script,
                )?;
            }
            Ok(())
        }
        action::TEAM_PARTIAL_USE_COMMANDBUTTON => {
            let (Some(team), Some(button)) = (
                team_named(list, ctx, &p[1].string),
                ctx.commands.find_button(&p[2].string),
            ) else {
                return Ok(());
            };
            let mut valid = Vec::new();
            for member in ctx.teams.teams[team].members.clone() {
                if crate::command_button::is_valid_to_use(list, ctx, member, button)? {
                    valid.push(member);
                }
            }
            // `percentage / 100.0f * objList.size()` in the source; retail
            // multiplies the size by the percentage, then by the rounded
            // reciprocal `0.01f` (0x625d23-0x625d2b).
            let count = (valid.len() as f32 * p[0].real * 0.01) as usize;
            for member in valid.into_iter().take(count) {
                crate::command_button::do_command_button(
                    list,
                    ctx,
                    member,
                    button,
                    CommandSource::Script,
                )?;
            }
            Ok(())
        }
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE => {
            // doTeamUseCommandButtonOnNearestObjectType: the team's group,
            // its button source object for the filters, and one target for
            // every member, carrying the button or not.
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            // The original creates the group before finding the button and
            // returns with it still alive when the button is missing
            // (`reference/.../ScriptActions.cpp:5733-5739`).
            let group_id = list.create_team_ai_group(ctx, team);
            let Some(button) = ctx.commands.find_button(&p[1].string) else {
                return Ok(());
            };
            let group = list.ai_group_members(group_id);
            if group.is_empty() {
                return Ok(());
            }
            let Some(source) = command_button_source_object(list, ctx, &group, button) else {
                return Ok(());
            };
            let player = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
            let center = team_center(list, &group);
            let off_map = list.objects[source].off_map;
            let object_type = &p[2].string;
            // A template by name first; only when none exists does the
            // original fall back to the named ObjectTypes list.
            let target = if let Some(template) = ctx.things.find_index(object_type) {
                let Some(target) =
                    nearest_template_target(list, ctx, center, player, off_map, template)?
                else {
                    return Ok(());
                };
                Some(target)
            } else {
                let types = object_type_list(list, object_type).unwrap_or_default();
                nearest_object_type_target(list, ctx, center, player, off_map, &types)?
            };
            match target {
                Some(target) => {
                    for member in group {
                        crate::command_button::do_command_button_at_object(
                            list,
                            ctx,
                            member,
                            button,
                            target,
                            CommandSource::Script,
                        )?;
                    }
                }
                // The original still calls groupDoCommandButtonAtObject
                // with a null target on this branch.
                None => command_button_at_no_object(list, ctx, &group, button)?,
            }
            Ok(())
        }
        action::TEAM_ATTACK_NAMED => {
            // doTeamAttackNamed: the team as a group attacks the unit.
            let (Some(team), Some(victim)) = (
                team_named(list, ctx, &p[0].string),
                unit_named(list, &p[1].string),
            ) else {
                return Ok(());
            };
            let group = list.create_team_ai_group(ctx, team);
            let members = list.ai_group_members(group);
            crate::ai::group::group_attack_object(
                list,
                ctx,
                &members,
                victim,
                NO_MAX_SHOTS_LIMIT,
                CommandSource::Script,
            )
        }
        action::TEAM_ATTACK_TEAM => {
            let (Some(attackers), Some(victims)) = (
                team_named(list, ctx, &p[0].string),
                team_named(list, ctx, &p[1].string),
            ) else {
                return Ok(());
            };
            list.create_team_ai_group(ctx, attackers);
            for member in crate::ai::group::team_group(list, ctx, attackers) {
                if let Some(module) = ai_module_of(list, member) {
                    crate::ai::hunt::ai_attack_team(
                        list,
                        ctx,
                        member,
                        module,
                        victims,
                        NO_MAX_SHOTS_LIMIT,
                        CommandSource::Script,
                    )?;
                }
            }
            Ok(())
        }
        action::NAMED_ATTACK_TEAM => {
            // doNamedAttackTeam: the named unit leaves its group, takes its
            // normal locomotors and hunts the team.
            let (Some(unit), Some(team)) = (
                unit_named(list, &p[0].string),
                team_named(list, ctx, &p[1].string),
            ) else {
                return Ok(());
            };
            let Some(module) = ai_module_of(list, unit) else {
                return Ok(());
            };
            list.leave_ai_group(unit);
            crate::spawn::choose_locomotor_set(list, ctx, unit, module, LOCOMOTORSET_NORMAL);
            crate::ai::hunt::ai_attack_team(
                list,
                ctx,
                unit,
                module,
                team,
                NO_MAX_SHOTS_LIMIT,
                CommandSource::Script,
            )
        }
        action::AI_PLAYER_BUILD_UPGRADE => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                crate::ai_player::build_upgrade(list, ctx, player, &p[1].string)?;
            }
            Ok(())
        }
        action::BUILD_TEAM => {
            if let Some(proto) = ctx.teams.find_team_prototype(&p[0].string, ctx.name_keys) {
                let owner = ctx.teams.prototypes[proto].owner;
                if ctx.players.players[owner].ai.is_some() {
                    crate::ai_team::build_specific_ai_team(list, ctx, owner, proto, true)?;
                }
            }
            Ok(())
        }
        action::RECRUIT_TEAM => {
            if let Some(proto) = ctx.teams.find_team_prototype(&p[0].string, ctx.name_keys) {
                let owner = ctx.teams.prototypes[proto].owner;
                if ctx.players.players[owner].ai.is_some() {
                    crate::ai_team::recruit_specific_ai_team(list, ctx, owner, proto, p[1].real)?;
                }
            }
            Ok(())
        }
        action::CREATE_REINFORCEMENT_TEAM => {
            crate::reinforce::do_create_reinforcements(list, ctx, &p[0].string, &p[1].string)
        }
        action::TEAM_WANDER | action::TEAM_PANIC => {
            let panic = a.action_type == action::TEAM_PANIC;
            let set = if panic {
                crate::module::LOCOMOTORSET_PANIC
            } else {
                crate::module::LOCOMOTORSET_WANDER
            };
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            for member in ctx.teams.teams[team].members.clone() {
                let Some(module) = ai_module_of(list, member) else {
                    continue;
                };
                let pos = list.objects[member].position;
                let Some(way) = closest_waypoint_on_path(ctx, pos, &p[1].string) else {
                    return Ok(());
                };
                crate::spawn::choose_locomotor_set(list, ctx, member, module, set);
                crate::ai::wander::ai_wander(
                    list,
                    ctx,
                    member,
                    module,
                    way,
                    panic,
                    CommandSource::Script,
                )?;
            }
            Ok(())
        }
        action::TEAM_WANDER_IN_PLACE => {
            let Some(team) = team_named(list, ctx, &p[0].string) else {
                return Ok(());
            };
            for member in ctx.teams.teams[team].members.clone() {
                let Some(module) = ai_module_of(list, member) else {
                    continue;
                };
                crate::spawn::choose_locomotor_set(
                    list,
                    ctx,
                    member,
                    module,
                    crate::module::LOCOMOTORSET_WANDER,
                );
                crate::ai::wander::ai_wander_in_place(
                    list,
                    ctx,
                    member,
                    module,
                    CommandSource::Script,
                )?;
            }
            Ok(())
        }
        action::OBJECT_ALLOW_BONUSES => {
            // `doEnableOrDisableObjectDifficultyBonuses`
            // (`reference/ea-ScriptActions.cpp:6363-6374`): every live
            // object, in the original's list order (newest first), turns
            // its bonuses on or off; they only apply in a single player
            // game.
            let enable = p[0].int != 0;
            for object in (0..list.objects.len()).rev() {
                if list.is_live(object) {
                    crate::object::set_receiving_difficulty_bonus(list, ctx, object, enable)?;
                }
            }
            engine(list).objects_should_receive_difficulty_bonus = enable;
            Ok(())
        }
        action::OBJECTLIST_ADDOBJECTTYPE => {
            let types = engine(list)
                .object_type_lists
                .entry(p[0].string.clone())
                .or_default();
            types.push(p[1].string.clone());
            Ok(())
        }
        action::OBJECTLIST_REMOVEOBJECTTYPE => {
            let e = engine(list);
            if let Some(types) = e.object_type_lists.get_mut(&p[0].string) {
                if let Some(at) = types.iter().position(|t| *t == p[1].string) {
                    types.remove(at);
                }
                if types.is_empty() {
                    e.object_type_lists.remove(&p[0].string);
                }
            }
            Ok(())
        }
        action::PLAYER_RELATES_PLAYER => {
            let from = player_named(list, ctx, &p[0].string);
            let to = player_named(list, ctx, &p[1].string);
            if let (Some(from), Some(to)) = (from, to) {
                ctx.players.players[from].set_player_relationship(to, relation(p[2].int));
            }
            Ok(())
        }
        action::TEAM_SET_OVERRIDE_RELATION_TO_PLAYER => {
            let team = team_named(list, ctx, &p[0].string);
            let key = ctx.name_keys.name_to_key(&p[1].string);
            let player = ctx.players.find_player_with_name_key(key);
            if let (Some(team), Some(player)) = (team, player) {
                ctx.teams.teams[team]
                    .player_relations
                    .insert(player, relation(p[2].int));
            }
            Ok(())
        }
        action::TEAM_SET_OVERRIDE_RELATION_TO_TEAM => {
            let team = team_named(list, ctx, &p[0].string);
            let other = team_named(list, ctx, &p[1].string);
            if let (Some(team), Some(other)) = (team, other) {
                ctx.teams.teams[team]
                    .team_relations
                    .insert(other, relation(p[2].int));
            }
            Ok(())
        }
        action::TEAM_REMOVE_ALL_OVERRIDE_RELATIONS => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                let team = &mut ctx.teams.teams[team];
                team.player_relations.clear();
                team.team_relations.clear();
            }
            Ok(())
        }
        action::PLAYER_SET_OVERRIDE_RELATION_TO_TEAM
        | action::PLAYER_REMOVE_OVERRIDE_RELATION_TO_TEAM => {
            let key = ctx.name_keys.name_to_key(&p[0].string);
            let player = ctx.players.find_player_with_name_key(key);
            let team = team_named(list, ctx, &p[1].string);
            if let (Some(player), Some(team)) = (player, team) {
                let relations = &mut ctx.players.players[player].team_relations;
                if a.action_type == action::PLAYER_SET_OVERRIDE_RELATION_TO_TEAM {
                    relations.insert(team, relation(p[2].int));
                } else {
                    relations.remove(&team);
                }
            }
            Ok(())
        }
        action::WAREHOUSE_SET_VALUE => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                // SupplyWarehouseDockUpdate::setCashValue; the look of it is
                // the client's.
                let boxes = (p[1].int as f32 / ctx.base_value_per_supply_box as f32).ceil() as i32;
                let found = list.objects[unit].modules.iter_mut().find_map(|m| match &mut m.state {
                    crate::module::ModuleState::Dock(dock) if dock.is_warehouse => Some(dock),
                    _ => None,
                });
                if let Some(dock) = found {
                    dock.boxes_stored = boxes;
                }
            }
            Ok(())
        }
        action::NAMED_SET_TOPPLE_DIRECTION => {
            let e = engine(list);
            if !p[0].string.is_empty() {
                e.topple_directions.insert(p[0].string.clone(), p[1].coord);
            }
            Ok(())
        }
        action::PLAYER_AFFECT_RECEIVING_EXPERIENCE => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].skill_points_modifier = p[1].real;
            }
            Ok(())
        }
        action::PLAYER_EXCLUDE_FROM_SCORE_SCREEN => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].list_in_score_screen = false;
            }
            Ok(())
        }
        // The score screen is the client's.
        // `ScriptActions::enableScoring`.
        action::ENABLE_SCORING => {
            ctx.players.scoring_enabled = true;
            Ok(())
        }
        action::DISABLE_SCORING => {
            ctx.players.scoring_enabled = false;
            Ok(())
        }
        action::PLAYER_ENABLE_BASE_CONSTRUCTION | action::PLAYER_DISABLE_BASE_CONSTRUCTION => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].can_build_base =
                    a.action_type == action::PLAYER_ENABLE_BASE_CONSTRUCTION;
            }
            Ok(())
        }
        action::PLAYER_ENABLE_UNIT_CONSTRUCTION | action::PLAYER_DISABLE_UNIT_CONSTRUCTION => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].can_build_units =
                    a.action_type == action::PLAYER_ENABLE_UNIT_CONSTRUCTION;
            }
            Ok(())
        }
        action::PLAYER_REPAIR_NAMED_STRUCTURE => {
            // doPlayerRepairStructure -> Player::repairStructure ->
            // AIPlayer::repairStructure.
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                if let Some(structure) = unit_named(list, &p[1].string) {
                    crate::ai_player::repair_structure(list, ctx, player, list.objects[structure].id);
                }
            }
            Ok(())
        }
        action::PLAYER_SET_MONEY => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].money = 0;
                deposit(ctx, player, p[1].int as u32);
            }
            Ok(())
        }
        action::PLAYER_GIVE_MONEY => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                if p[1].int < 0 {
                    let money = &mut ctx.players.players[player].money;
                    *money = money.saturating_sub(p[1].int.unsigned_abs());
                } else {
                    deposit(ctx, player, p[1].int as u32);
                }
            }
            Ok(())
        }
        action::PLAYER_GRANT_SCIENCE => {
            let player = player_named(list, ctx, &p[0].string);
            let science = ctx.name_keys.name_to_key(&p[1].string);
            if let Some(player) = player {
                if ctx.sciences.find(science).is_some_and(|info| info.grantable) {
                    crate::special_power::add_science(list, ctx, player, science)?;
                }
            }
            Ok(())
        }
        action::PLAYER_PURCHASE_SCIENCE => {
            let player = player_named(list, ctx, &p[0].string);
            let science = ctx.name_keys.name_to_key(&p[1].string);
            if let Some(player) = player {
                if ctx.sciences.find(science).is_some() {
                    crate::special_power::attempt_to_purchase_science(list, ctx, player, science)?;
                }
            }
            Ok(())
        }
        action::PLAYER_SET_RANKLEVELLIMIT => {
            // `GameLogic::setRankLevelLimit` keeps the limit at 1 or more.
            list.rank_level_limit = p[0].int.max(1);
            Ok(())
        }
        action::PLAYER_SET_RANKLEVEL | action::PLAYER_ADD_RANKLEVEL => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                let mut level = p[1].int;
                if a.action_type == action::PLAYER_ADD_RANKLEVEL {
                    level += ctx.players.players[player].rank_level;
                }
                crate::special_power::set_rank_level(list, ctx, player, level)?;
            }
            Ok(())
        }
        action::PLAYER_ADD_SKILLPOINTS => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                crate::special_power::add_skill_points(list, ctx, player, p[1].int)?;
            }
            Ok(())
        }
        action::PLAYER_CREATE_TEAM_FROM_CAPTURED_UNITS => {
            // `doCreateTeamFromCapturedUnits` finds the team, then has an
            // empty body.
            Ok(())
        }
        action::PLAYER_SELECT_SKILLSET => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                if let Some(ai) = ctx.players.players[player].ai.as_mut() {
                    ai.skillset_selector = usize::try_from(p[1].int - 1).ok();
                }
            }
            Ok(())
        }
        action::SCRIPTING_OVERRIDE_HULK_LIFETIME => {
            list.hulk_max_lifetime_override = if p[0].real < 0.0 {
                -1
            } else {
                (p[0].real * LOGICFRAMES_PER_SECOND) as i32
            };
            Ok(())
        }
        action::TEAM_SET_STATE => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                ctx.teams.teams[team].state.clone_from(&p[1].string);
            }
            Ok(())
        }
        action::NAMED_SET_STEALTH_ENABLED => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                crate::properties::set_script_status(
                    list,
                    unit,
                    crate::properties::OBJECT_STATUS_SCRIPT_UNSTEALTHED,
                    p[1].int == 0,
                    ctx,
                );
            }
            Ok(())
        }
        action::TEAM_SET_STEALTH_ENABLED => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                let unstealthed = p[1].int == 0;
                for member in ctx.teams.teams[team].members.clone() {
                    crate::properties::set_script_status(
                        list,
                        member,
                        crate::properties::OBJECT_STATUS_SCRIPT_UNSTEALTHED,
                        unstealthed,
                        ctx,
                    );
                }
            }
            Ok(())
        }
        action::NAMED_SET_HELD => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                if p[1].int != 0 {
                    crate::properties::set_disabled(list, unit, DISABLED_HELD, ctx);
                } else {
                    crate::properties::clear_disabled(list, unit, DISABLED_HELD, ctx);
                }
            }
            Ok(())
        }
        action::NAMED_SET_EVAC_LEFT_OR_RIGHT => {
            // doNamedSetGarrisonEvacDisposition: a garrison stores any value
            // (only left and right differ from bursting from the center);
            // every other contain ignores it.
            if let Some(unit) = unit_named(list, &p[0].string) {
                crate::contain::set_evac_disposition(list, unit, p[1].int);
            }
            Ok(())
        }
        action::NAMED_DAMAGE => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                attempt_damage(list, ctx, unit, &unresistable(p[1].int as f32))?;
            }
            Ok(())
        }
        action::NAMED_KILL => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                kill(list, ctx, unit)?;
            }
            Ok(())
        }
        action::UNIT_DESTROY_ALL_CONTAINED => {
            // doDestroyAllContained: every rider `iterateContained` reaches
            // dies, and the container stays.
            let Some(unit) = unit_named(list, &p[0].string) else {
                return Ok(());
            };
            if crate::contain::contain_count(list, ctx, unit) == 0 {
                return Ok(());
            }
            for rider in contained_riders(list, ctx, unit) {
                kill(list, ctx, rider)?;
            }
            Ok(())
        }
        action::NAMED_DELETE => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                destroy_object(list, ctx, unit)?;
            }
            Ok(())
        }
        action::TEAM_DELETE | action::TEAM_DELETE_LIVING => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                delete_team(list, ctx, team, a.action_type == action::TEAM_DELETE_LIVING)?;
            }
            Ok(())
        }
        action::TEAM_KILL => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                kill_team(list, ctx, team)?;
            }
            Ok(())
        }
        action::DAMAGE_MEMBERS_OF_TEAM => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                for member in ctx.teams.teams[team].members.clone() {
                    let o = &list.objects[member];
                    if o.effectively_dead || o.status & crate::object::OBJECT_STATUS_DESTROYED != 0 {
                        continue;
                    }
                    if p[1].real < 0.0 {
                        kill(list, ctx, member)?;
                    } else {
                        attempt_damage(list, ctx, member, &unresistable(p[1].real))?;
                    }
                }
            }
            Ok(())
        }
        action::CREATE_NAMED_ON_TEAM_AT_WAYPOINT | action::CREATE_UNNAMED_ON_TEAM_AT_WAYPOINT => {
            let named = a.action_type == action::CREATE_NAMED_ON_TEAM_AT_WAYPOINT;
            let empty = Vec::new();
            let (name, rest) = if named {
                (&p[0].string, &p[1..])
            } else {
                (&empty, &p[..])
            };
            let made = create_object(list, ctx, name, &rest[0].string, &rest[1].string)?;
            if let (Some(made), Some(location)) = (made, waypoint_location(ctx, &rest[2].string)) {
                set_position(list, ctx, made, location)?;
            }
            Ok(())
        }
        action::CREATE_OBJECT | action::UNIT_SPAWN_NAMED_LOCATION_ORIENTATION => {
            let named = a.action_type == action::UNIT_SPAWN_NAMED_LOCATION_ORIENTATION;
            let empty = Vec::new();
            let (name, rest) = if named {
                (&p[0].string, &p[1..])
            } else {
                (&empty, &p[..])
            };
            let made = create_object(list, ctx, name, &rest[0].string, &rest[1].string)?;
            if let Some(made) = made {
                let angle = rest[3].real;
                crate::object::set_orientation(list, ctx, made, angle)?;
                set_position(list, ctx, made, rest[2].coord)?;
                let thing = &ctx.things.templates[list.objects[made].template];
                if crate::game_logic::is_kind_of(thing, "BLAST_CRATER") {
                    if let Some(terrain) = ctx.terrain {
                        let (geometry, position) =
                            (list.objects[made].geometry, list.objects[made].position);
                        terrain.create_crater_in_terrain(&geometry, position);
                    }
                    // The footprint is permanent: the original adds it to
                    // the pathfinder after gouging out the terrain.
                    crate::pathfind::add_object_to_pathfind_map(list, ctx, made);
                }
            }
            Ok(())
        }
        // `cameraModFreezeTime` latches W3DView's
        // `m_freezeTimeForCameraMovement` (reference/ea-ScriptActions.cpp:
        // 6530-6532). `GameLogic::update` skips the rest of the logic frame
        // while that view state is frozen and a camera movement is
        // unfinished (reference/ea-GameLogic.cpp:3627-3636). Without a view
        // to time the camera paths there is nothing to wait for, and the
        // freeze cannot be a no-op.
        action::CAMERA_MOD_FREEZE_TIME => match crate::script_engine::view(list) {
            Some(view) => {
                view.0.borrow_mut().action(a, list, ctx);
                Ok(())
            }
            None => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "CAMERA_MOD_FREEZE_TIME freezes logic frames until the view's \
                 camera movement finishes, which needs the camera paths' timing",
            )),
        },
        // The camera.
        action::MOVE_CAMERA_TO
        | action::MOVE_CAMERA_TO_SELECTION
        | action::CAMERA_MOVE_HOME
        | action::CAMERA_SET_DEFAULT
        | action::CAMERA_MOD_SET_FINAL_SPEED_MULTIPLIER
        | action::CAMERA_MOD_SET_ROLLING_AVERAGE
        | action::SET_VISUAL_SPEED_MULTIPLIER
        | action::CAMERA_MOTION_BLUR
        | action::CAMERA_MOTION_BLUR_FOLLOW
        | action::CAMERA_SET_AUDIBLE_DISTANCE
        | action::CAMERA_ENABLE_SLAVE_MODE
        | action::CAMERA_DISABLE_SLAVE_MODE
        // The display's movies and the in-game UI's text, the radar's
        // hiding and the timer display (`TheDisplay`, `TheInGameUI`,
        // `TheRadar`), and the drawables' emoticons.
        | action::MOVIE_PLAY_FULLSCREEN
        | action::MOVIE_PLAY_RADAR
        | action::DISPLAY_TEXT
        | action::DISPLAY_CINEMATIC_TEXT
        | action::RADAR_DISABLE
        | action::RADAR_REVERT_TO_NORMAL
        | action::ENABLE_COUNTDOWN_TIMER_DISPLAY
        | action::TEAM_SET_EMOTICON
        | action::NAMED_SET_EMOTICON
        | action::SETUP_CAMERA
        | action::ZOOM_CAMERA
        | action::PITCH_CAMERA
        | action::ROTATE_CAMERA
        | action::RESET_CAMERA
        | action::CAMERA_MOD_LOOK_TOWARD
        | action::CAMERA_MOD_SET_FINAL_ZOOM
        | action::CAMERA_MOD_SET_FINAL_PITCH
        | action::CAMERA_MOD_FINAL_LOOK_TOWARD
        | action::CAMERA_MOD_FREEZE_ANGLE
        // CAMERA_MOTION_BLUR_END_FOLLOW only sets the view filter
        // (reference/ea-ScriptActions.cpp:6974).
        | action::CAMERA_MOTION_BLUR_END_FOLLOW
        | action::CAMERA_LOOK_TOWARD_WAYPOINT
        | action::CAMERA_LOOK_TOWARD_OBJECT
        | action::CAMERA_FOLLOW_NAMED
        | action::CAMERA_STOP_FOLLOW
        | action::CAMERA_TETHER_NAMED
        | action::CAMERA_STOP_TETHER_NAMED
        | action::CAMERA_MOTION_BLUR_JUMP
        | action::CAMERA_LETTERBOX_BEGIN
        | action::CAMERA_LETTERBOX_END
        | action::CAMERA_BW_MODE_BEGIN
        | action::CAMERA_BW_MODE_END
        | action::CAMERA_ADD_SHAKER_AT
        | action::CAMERA_FADE_ADD
        | action::CAMERA_FADE_MULTIPLY
        | action::CAMERA_FADE_SUBTRACT
        | action::MOVE_CAMERA_ALONG_WAYPOINT_PATH
        | action::SCREEN_SHAKE
        | action::RESIZE_VIEW_GUARDBAND
        | action::OVERSIZE_TERRAIN
        // Sound and music.
        | action::MUSIC_SET_TRACK
        | action::MUSIC_SET_VOLUME
        | action::SOUND_SET_VOLUME
        | action::SPEECH_SET_VOLUME
        | action::SOUND_DISABLE_TYPE
        | action::SOUND_ENABLE_TYPE
        | action::SOUND_ENABLE_ALL
        | action::SOUND_REMOVE_ALL_DISABLED
        | action::SOUND_REMOVE_TYPE
        | action::SOUND_AMBIENT_PAUSE
        | action::SOUND_AMBIENT_RESUME
        | action::AUDIO_OVERRIDE_VOLUME_TYPE
        | action::AUDIO_RESTORE_VOLUME_TYPE
        | action::AUDIO_RESTORE_VOLUME_ALL_TYPE
        | action::RESUME_BACKGROUND_SOUNDS
        | action::SUSPEND_BACKGROUND_SOUNDS
        | action::ENABLE_OBJECT_SOUND
        | action::DISABLE_OBJECT_SOUND
        | action::EVA_SET_ENABLED_DISABLED
        // The radar's events and the screen's text, flashes and input.
        | action::RADAR_CREATE_EVENT
        | action::OBJECT_CREATE_RADAR_EVENT
        | action::TEAM_CREATE_RADAR_EVENT
        | action::RADAR_FORCE_ENABLE
        | action::RADAR_ENABLE
        | action::REFRESH_RADAR
        | action::SHOW_MILITARY_CAPTION
        | action::INGAME_POPUP_MESSAGE
        | action::DISPLAY_COUNTER
        | action::HIDE_COUNTER
        | action::DISPLAY_COUNTDOWN_TIMER
        | action::HIDE_COUNTDOWN_TIMER
        | action::DISABLE_COUNTDOWN_TIMER_DISPLAY
        | action::DISABLE_SPECIAL_POWER_DISPLAY
        | action::ENABLE_SPECIAL_POWER_DISPLAY
        | action::NAMED_HIDE_SPECIAL_POWER_DISPLAY
        | action::NAMED_SHOW_SPECIAL_POWER_DISPLAY
        | action::CAMEO_FLASH
        | action::NAMED_FLASH
        | action::NAMED_FLASH_WHITE
        | action::TEAM_FLASH
        | action::TEAM_FLASH_WHITE
        | action::NAMED_CUSTOM_COLOR
        | action::DISABLE_INPUT
        | action::ENABLE_INPUT
        | action::DISABLE_BORDER_SHROUD
        | action::ENABLE_BORDER_SHROUD
        | action::OPTIONS_SET_OCCLUSION_MODE
        | action::OPTIONS_SET_DRAWICON_UI_MODE
        | action::OPTIONS_SET_PARTICLE_CAP_MODE
        | action::SET_FPS_LIMIT
        | action::DRAW_SKYBOX_BEGIN
        | action::DRAW_SKYBOX_END
        | action::SHOW_WEATHER
        | action::SET_INFANTRY_LIGHTING_OVERRIDE
        | action::RESET_INFANTRY_LIGHTING_OVERRIDE
        | action::DEBUG_MESSAGE_BOX
        | action::DEBUG_STRING => {
            if let Some(actions) = &mut engine(list).client_actions {
                actions.push(a.clone());
            }
            if let Some(view) = crate::script_engine::view(list) {
                view.0.borrow_mut().action(a, list, ctx);
            }
            Ok(())
        }
        _ => {
            let name = ACTION_TEMPLATES
                .get(a.action_type as usize)
                .map_or("?", |template| template.0);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("the script action {name} is not ported"),
            ))
        }
    }
}
