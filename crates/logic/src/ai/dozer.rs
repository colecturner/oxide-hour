// Based on EA's DozerAIUpdate.cpp, AIPlayer.cpp and Player.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `DozerPrimaryStateMachine`, which dozers run and workers run while they
//! act as dozers: it stays idle until told to build, then goes to the
//! target, works at its dock point until the structure is finished, and
//! moves away. Repairing and fortifying are not ported, and the model
//! conditions and sounds it sets are the client's.

use super::attack::ai_attack_object_with_max_shots;
use super::mood::is_able_to_attack_specific_object;
use super::moving::ai_move_to_position;
use super::{ai, ai_mut, unsupported, AI_SLEEP};
use crate::ai_player::{ai_idle, new_build_task, on_structure_produced};
use crate::art::condition_bit;
use crate::body::{health, internal_change_health, max_health};
use crate::contain::relationship;
use crate::energy::adjust_power_for_player;
use crate::game_logic::is_kind_of;
use crate::module::{
    CommandSource, DozerAction, DozerIdle, DozerPrimary, ModuleState,
    WEAPONSET_MINE_CLEARING_DETAIL,
};
use crate::object::{
    NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{
    boundary_distance_2d_from, closest_object_by_center, handle_partition_cell_maintenance,
    is_fogged_for, objects_in_range, DistanceCalc,
};
use crate::pathfind::ai_module;
use crate::pathfind::destination::adjust_to_possible_destination;
use crate::pathfind::{add_object_to_pathfind_map, remove_object_from_pathfind_map};
use crate::physics::bounding_sphere_radius;
use crate::player::{PlayerType, Relationship};
use crate::production::calc_time_to_build;
use crate::upgrade::{controlling_player, on_build_complete, update_upgrade_modules};
use std::io;

/// `MIN_ACTION_TOLERANCE`.
const MIN_ACTION_TOLERANCE: f32 = 70.0;
/// `OBJECT_STATUS_RECONSTRUCTING`.
const OBJECT_STATUS_RECONSTRUCTING: u128 = 1 << 21;
/// `DISABLED_UNMANNED`.
const DISABLED_UNMANNED: u32 = 1 << 5;

fn dozer(list: &ObjectList, object: usize, module: usize) -> &DozerIdle {
    ai(list, object, module)
        .dozer
        .as_ref()
        .expect("a dozer's primary machine")
}

fn dozer_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut DozerIdle {
    ai_mut(list, object, module)
        .dozer
        .as_mut()
        .expect("a dozer's primary machine")
}

/// Whether the dozer has a current task (`getCurrentTask`).
pub(crate) fn has_current_task(list: &ObjectList, object: usize, module: usize) -> bool {
    dozer(list, object, module).primary != DozerPrimary::Idle
}

/// `DozerPrimaryStateMachine::updateStateMachine`: the current state's
/// update and its transitions.
pub(crate) fn update_primary(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    bored_time: f32,
    bored_range: f32,
) -> io::Result<()> {
    if has_current_task(list, object, module) {
        return update_action(list, ctx, object, module);
    }
    primary_idle(list, ctx, object, module, bored_time, bored_range)?;
    check_idle_transitions(list, object, module);
    Ok(())
}

/// The idle state's transition, `isBuildMostImportant`: idle, the most
/// recent command is to build (a command of frame 0 is never the most
/// recent). It runs the idle state's `onExit` and `DozerActionState`'s
/// `onEnter`, resetting its action machine.
pub(crate) fn check_idle_transitions(list: &mut ObjectList, object: usize, module: usize) {
    let building = ai(list, object, module).is_idle()
        && dozer(list, object, module)
            .build_task
            .as_ref()
            .is_some_and(|task| task.order_frame > 0);
    if building {
        let d = dozer_mut(list, object, module);
        if d.is_marked_as_idle {
            d.idle_player_number = -1;
            d.is_marked_as_idle = false;
        }
        d.primary = DozerPrimary::Build(DozerAction::PickActionPos);
    }
}

/// `DozerPrimaryIdleState::update`: with the AI idle, listed as an idle
/// worker once; busy, taken off the list, its idle time starting again.
/// Bored after the bored time with nothing pending, it looks for something
/// to repair (which is an error, if found), then for a mine to clear.
fn primary_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    bored_time: f32,
    bored_range: f32,
) -> io::Result<()> {
    let now = ctx.frame;
    let player = controlling_player(list, ctx, object) as i32;
    let o = &mut list.objects[object];
    let ModuleState::Ai(ai) = &mut o.modules[module].state else {
        unreachable!("an AI module");
    };
    let ai_idle = ai.is_idle();
    let idle = ai.dozer.as_mut().expect("a dozer's primary machine");
    if ai_idle && !idle.is_marked_as_idle {
        idle.idle_player_number = player;
        idle.is_marked_as_idle = true;
        o.weapon_set_flags |= WEAPONSET_MINE_CLEARING_DETAIL;
    }
    if idle.is_marked_as_idle && !ai_idle {
        idle.idle_player_number = -1;
        idle.is_marked_as_idle = false;
    }
    if !ai_idle {
        idle.idle_too_long_timestamp = now;
    }
    if now.wrapping_sub(idle.idle_too_long_timestamp) as f32 > bored_time
        && idle.build_task.is_none()
    {
        idle.idle_too_long_timestamp = now;
        let player = controlling_player(list, ctx, object);
        let range = if ctx.players.players[player].player_type == PlayerType::Computer {
            ctx.ai_data.ai_dozer_bored_radius_modifier * bored_range
        } else {
            bored_range
        };
        if find_object_to_repair(list, ctx, object, range)?.is_some() {
            return Err(unsupported("a dozer's repairing is not ported"));
        }
        list.objects[object].weapon_set_flags |= WEAPONSET_MINE_CLEARING_DETAIL;
        if let Some(mine) = find_mine(list, ctx, object, range)? {
            ai_attack_object_with_max_shots(
                list,
                ctx,
                object,
                module,
                mine,
                1,
                CommandSource::Dozer,
            )?;
        }
    }
    Ok(())
}

/// `findObjectToRepair`: the closest of the player's structures on the
/// same side of the map's edge that the dozer can repair, by center.
fn find_object_to_repair(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    dozer: usize,
    range: f32,
) -> io::Result<Option<usize>> {
    let player = controlling_player(list, ctx, dozer);
    let found = objects_in_range(list, dozer, range, DistanceCalc::Center2d, |other| {
        let thing = &ctx.things.templates[list.objects[other].template];
        Ok(controlling_player(list, ctx, other) == player
            && is_kind_of(thing, "STRUCTURE")
            && list.objects[other].off_map == list.objects[dozer].off_map)
    })?;
    let center = list.objects[dozer].position;
    let distance_sqr = |other: usize| {
        let p = list.objects[other].position;
        (p[0] - center[0]) * (p[0] - center[0]) + (p[1] - center[1]) * (p[1] - center[1])
    };
    let mut closest: Option<(usize, f32)> = None;
    for other in found {
        if !can_repair_object(list, ctx, dozer, other) {
            continue;
        }
        let dist = distance_sqr(other);
        if closest.is_none_or(|(_, best)| dist < best) {
            closest = Some((other, dist));
        }
    }
    Ok(closest.map(|(other, _)| other))
}

/// `ActionManager::canRepairObject`, from the AI: no enemy's, dead,
/// bridge, rebuild hole, or thing being built; a dozer on a structure
/// short of full health that its human player can see, and not from
/// inside a transport.
fn can_repair_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    dozer: usize,
    target: usize,
) -> bool {
    let (me, it) = (&list.objects[dozer], &list.objects[target]);
    let thing = &ctx.things.templates[it.template];
    let player = controlling_player(list, ctx, dozer);
    relationship(list, ctx, dozer, target) != Relationship::Enemies
        && !it.effectively_dead
        && !is_kind_of(thing, "BRIDGE")
        && !is_kind_of(thing, "BRIDGE_TOWER")
        && (me.status | it.status) & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
        && !is_kind_of(thing, "REBUILD_HOLE")
        && is_kind_of(&ctx.things.templates[me.template], "DOZER")
        && is_kind_of(thing, "STRUCTURE")
        && health(it) != max_health(it)
        && !(ctx.players.players[player].player_type == PlayerType::Human
            && is_fogged_for(list, ctx, dozer, target))
        && me.contained_by.is_none()
}

/// `findMine`: the closest enemy or neutral thing the dozer can attack,
/// by center. Its allies' mines it leaves.
fn find_mine(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    dozer: usize,
    range: f32,
) -> io::Result<Option<usize>> {
    closest_object_by_center(list, dozer, range, |other| {
        Ok(
            relationship(list, ctx, dozer, other) != Relationship::Allies
                && is_able_to_attack_specific_object(
                    list,
                    ctx,
                    dozer,
                    other,
                    CommandSource::Dozer,
                )?
                && list.objects[other].off_map == list.objects[dozer].off_map,
        )
    })
}

/// Back to the primary idle state, by its transition or
/// `resetToDefaultState`: `DozerActionState::onExit`, the idle state's
/// `onEnter`, and its transitions.
fn enter_primary_idle(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let now = ctx.frame;
    let d = dozer_mut(list, object, module);
    d.primary = DozerPrimary::Idle;
    d.goal = INVALID_ID;
    d.idle_too_long_timestamp = now;
    d.is_marked_as_idle = false;
    list.objects[object].weapon_set_flags |= WEAPONSET_MINE_CLEARING_DETAIL;
    check_idle_transitions(list, object, module);
}

/// `cancelTask(DOZER_TASK_BUILD)`, if it is pending: `internalCancelTask`,
/// which idles the AI, and the machine's reset. The task to go back to is
/// the original's only for a player's commands.
pub(crate) fn cancel_build_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let module = ai_module(list, object).expect("a dozer's AI");
    if dozer(list, object, module).build_task.is_none() {
        return Ok(());
    }
    dozer_mut(list, object, module).build_task = None;
    ai_idle(list, ctx, object)?;
    enter_primary_idle(list, ctx, object, module);
    Ok(())
}

/// `aiResumeConstruction` through the dozer's and worker's `aiDoCommand`:
/// the dead and a computer player's sleeping units ignore it. With no
/// current task it goes idle, to respond at once, and takes the structure
/// if it may (`canResumeConstructionOf`): an ally's, under construction,
/// and not the task of a builder already at it.
pub(crate) fn ai_resume_construction(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    target: usize,
) -> io::Result<()> {
    let module = ai_module(list, object).expect("a dozer's AI");
    list.objects[object].module_conditions &= !condition_bit("ACTIVELY_CONSTRUCTING");
    let o = &list.objects[object];
    let player = controlling_player(list, ctx, object);
    let computer = ctx.players.players[player].player_type != PlayerType::Human;
    if o.effectively_dead || (computer && ai(list, object, module).attitude == AI_SLEEP) {
        return Ok(());
    }
    if !has_current_task(list, object, module) {
        ai_idle(list, ctx, object)?;
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    let same = player == controlling_player(list, ctx, target);
    if !is_kind_of(thing, "DOZER")
        || (!same && relationship(list, ctx, object, target) != Relationship::Allies)
        || list.objects[target].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
        || list.objects[object].effectively_dead
    {
        return Ok(());
    }
    if let Some(builder) = list.find(list.objects[target].builder) {
        if let Some(module) = ai_module(list, builder) {
            let target_id = list.objects[target].id;
            let d = ai(list, builder, module).dozer.as_ref();
            let at_it = d.is_some_and(|d| {
                d.primary != DozerPrimary::Idle
                    && d.build_task.as_ref().is_some_and(|t| t.target == target_id)
            });
            if at_it {
                return Ok(());
            }
        }
    }
    new_build_task(list, ctx, object, target)
}

/// `internalTaskComplete(DOZER_TASK_BUILD)`.
fn task_complete(list: &mut ObjectList, object: usize, module: usize) {
    dozer_mut(list, object, module).build_task = None;
}

/// `DozerActionStateMachine::updateStateMachine`, the build task's: each
/// state's update and transition. Its end, either way, is the primary
/// machine's return to idle.
fn update_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let DozerPrimary::Build(action) = dozer(list, object, module).primary else {
        unreachable!("a dozer's task");
    };
    match action {
        DozerAction::PickActionPos => pick_action_position(list, ctx, object, module),
        DozerAction::MoveToActionPos => {
            move_to_action_position(list, object, module);
            Ok(())
        }
        DozerAction::SelectBuildDock
        | DozerAction::MovingToBuildDock
        | DozerAction::BuildAtDock => {
            if !do_action(list, ctx, object, module)? {
                return Ok(());
            }
            enter_primary_idle(list, ctx, object, module);
            Ok(())
        }
    }
}

/// `DozerActionPickActionPosState::update`: with its target gone, the
/// task is cancelled (`cancelTask`, which idles the AI and resets the
/// primary machine). Otherwise it heads for the task's start, ignoring
/// the target as an obstacle.
fn pick_action_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let task = dozer(list, object, module).build_task.clone();
    let goal = task.as_ref().and_then(|task| list.find(task.target));
    let (Some(task), Some(goal)) = (task, goal) else {
        dozer_mut(list, object, module).build_task = None;
        ai_idle(list, ctx, object)?;
        enter_primary_idle(list, ctx, object, module);
        return Ok(());
    };
    let goal_id = list.objects[goal].id;
    let d = dozer_mut(list, object, module);
    d.goal = goal_id;
    d.goal_position = task.dock_start;
    d.primary = DozerPrimary::Build(DozerAction::MoveToActionPos);
    ai_mut(list, object, module).ignore_obstacle = goal_id;
    ai_move_to_position(
        list,
        ctx,
        object,
        module,
        task.dock_start,
        CommandSource::Ai,
    )
}

/// `DozerActionMoveToActionPosState::update`: with no goal, or another
/// builder of it (which ends the task), or idle while not yet close
/// enough, it picks again; close enough, it works.
fn move_to_action_position(list: &mut ObjectList, object: usize, module: usize) {
    let d = dozer(list, object, module);
    let (goal, position) = (d.goal, d.goal_position);
    let Some(goal) = list.find(goal) else {
        // A failure goes back to picking, which finds the target gone.
        dozer_mut(list, object, module).primary = DozerPrimary::Build(DozerAction::PickActionPos);
        return;
    };
    let id = list.objects[object].id;
    if list.objects[goal].builder != id {
        // Failure goes back to picking, with no task to find a target by.
        task_complete(list, object, module);
        let d = dozer_mut(list, object, module);
        d.goal = INVALID_ID;
        d.primary = DozerPrimary::Build(DozerAction::PickActionPos);
        return;
    }
    let (_, dist_sqr) = boundary_distance_2d_from(list, position, object, f32::MAX);
    const SLOP: f32 = 15.0;
    let allowable =
        MIN_ACTION_TOLERANCE.max(bounding_sphere_radius(&list.objects[object].geometry) + SLOP);
    if dist_sqr <= allowable * allowable {
        dozer_mut(list, object, module).primary = DozerPrimary::Build(DozerAction::SelectBuildDock);
        return;
    }
    if ai(list, object, module).is_idle() {
        dozer_mut(list, object, module).primary = DozerPrimary::Build(DozerAction::PickActionPos);
    }
}

/// `DozerActionDoActionState::update` for building: to the dock point,
/// then each frame the structure gains its share of percent and health
/// and has this builder, until it is finished. While it works it clears
/// no mines. True when the machine has ended.
fn do_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let goal = dozer(list, object, module).goal;
    let Some(goal) = list.find(goal) else {
        return Ok(true);
    };
    if list.objects[object].disabled_mask & DISABLED_UNMANNED != 0
        || controlling_player(list, ctx, object) != controlling_player(list, ctx, goal)
    {
        return Ok(true);
    }
    let DozerPrimary::Build(mut action) = dozer(list, object, module).primary else {
        unreachable!("a dozer's build task");
    };
    if action == DozerAction::SelectBuildDock {
        let dock = dozer(list, object, module)
            .build_task
            .as_ref()
            .map(|task| task.dock_action);
        if let Some(dock) = dock {
            ai_move_to_position(list, ctx, object, module, dock, CommandSource::Ai)?;
        }
        action = DozerAction::MovingToBuildDock;
    }
    if action == DozerAction::MovingToBuildDock && ai(list, object, module).is_idle() {
        action = DozerAction::BuildAtDock;
    }
    dozer_mut(list, object, module).primary = DozerPrimary::Build(action);
    if action == DozerAction::BuildAtDock {
        let player = controlling_player(list, ctx, object);
        let plan = list.objects[goal].template;
        let frames = calc_time_to_build(list, ctx, player, plan);
        let percent = if frames == 0 {
            1.0
        } else {
            100.0 / frames as f32
        };
        list.objects[goal].construction_percent += percent;
        let thing = &ctx.things.templates[plan];
        let health = max_health(&list.objects[goal]) / frames as f32;
        internal_change_health(&mut list.objects[goal], thing, &ctx.body, health);
        let id = list.objects[object].id;
        list.objects[goal].producer = id;
        list.objects[goal].builder = id;
        if list.objects[goal].construction_percent >= 100.0 {
            finish_structure(list, ctx, object, module, goal, player)?;
            return Ok(true);
        }
    }
    list.objects[object].weapon_set_flags &= !WEAPONSET_MINE_CLEARING_DETAIL;
    Ok(false)
}

/// The structure's completion, in `DozerActionDoActionState::update` and
/// `Player::onStructureConstructionComplete`: its footprint made anew, its
/// power counting, the AI told, the create modules' `onBuildComplete`, the
/// partition's and the upgrade modules' turn; the dozer moves off to its
/// end point and may clear mines. Scores are not ported.
fn finish_structure(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    player: usize,
) -> io::Result<()> {
    let o = &mut list.objects[goal];
    o.status &= !(OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_RECONSTRUCTING);
    o.construction_percent = CONSTRUCTION_COMPLETE;
    remove_object_from_pathfind_map(list, ctx, goal)?;
    add_object_to_pathfind_map(list, ctx, goal);
    adjust_power_for_player(list, ctx, goal, player, true);
    on_structure_produced(list, ctx, player, goal)?;
    on_build_complete(list, goal, ctx)?;
    handle_partition_cell_maintenance(list, ctx, goal);
    update_upgrade_modules(list, goal, ctx)?;
    let mut pos = dozer(list, object, module)
        .build_task
        .as_ref()
        .map_or(list.objects[object].position, |task| task.dock_end);
    adjust_to_possible_destination(list, ctx, object, &mut pos)?;
    ai_move_to_position(list, ctx, object, module, pos, CommandSource::Ai)?;
    task_complete(list, object, module);
    Ok(())
}
