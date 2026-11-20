// Based on EA's DozerAIUpdate.cpp, AIPlayer.cpp and Player.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `DozerPrimaryStateMachine`, which dozers run and workers run while they
//! act as dozers: it stays idle until told to build or repair, then goes to
//! the target, works at its dock point until the structure is finished, and
//! moves away. Fortifying is not ported, and the model conditions and
//! sounds it sets are the client's.

use super::attack::ai_attack_object_with_max_shots;
use super::mood::is_able_to_attack_specific_object;
use super::moving::ai_move_to_position;
use super::{ai, ai_mut, AI_SLEEP};
use crate::ai_player::{
    ai_idle, get_sole_healing_benefactor, new_build_task, on_structure_produced,
    private_repair as ai_private_repair,
};
use crate::art::condition_bit;
use crate::body::{health, internal_change_health, max_health};
use crate::contain::relationship;
use crate::energy::adjust_power_for_player;
use crate::module::{
    CommandSource, DozerAction, DozerIdle, DozerPrimary, ModuleKind, ModuleState,
    WEAPONSET_MINE_CLEARING_DETAIL,
};
use crate::object::{
    clear_weapon_set_flag, set_weapon_set_flag, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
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
use crate::propaganda::attempt_healing_from_sole_benefactor;
use crate::upgrade::{controlling_player, on_build_complete, update_upgrade_modules};
use iron_dunes_data::thing::ThingFactory;
use iron_dunes_map::sides::BuildListInfo;
use std::io;

/// `MIN_ACTION_TOLERANCE`.
const MIN_ACTION_TOLERANCE: f32 = 70.0;
/// `DISABLED_UNMANNED`.
const DISABLED_UNMANNED: u32 = 1 << 5;
/// `LOGICFRAMES_PER_SECOND`, the divisor of the repair rate.
const LOGICFRAMES_PER_SECOND: f32 = 30.0;
/// `BuildListInfo::UNLIMITED_REBUILDS`.
const UNLIMITED_REBUILDS: i32 = -1;

/// `ThingTemplate::isEquivalentTo` for two build-list plans: the same
/// template, one reskinned from the other or both from the same one, or
/// one a build variation of the other.
fn plans_equivalent(things: &ThingFactory, a: usize, b: usize) -> bool {
    if a == b {
        return true;
    }
    let (ta, tb) = (&things.templates[a], &things.templates[b]);
    let from = |t: &iron_dunes_data::thing::ThingTemplate| {
        t.reskinned_from
            .as_deref()
            .and_then(|name| things.find_index(name))
    };
    let (fa, fb) = (from(ta), from(tb));
    if fa == Some(b) || fb == Some(a) || (fa.is_some() && fa == fb) {
        return true;
    }
    ta.build_variations
        .iter()
        .any(|v| v.eq_ignore_ascii_case(&tb.name))
        || tb
            .build_variations
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&ta.name))
}

/// `AISkirmishPlayer::processBaseBuilding`'s choice of one build-list entry
/// (`reference/ea-AISkirmishPlayer.cpp:204-253`): the first safe priority
/// entry, else the first safe, unbuilt automatic entry a dozer can make
/// with rebuilds left, but the first structural power plant instead while
/// the player is under-powered or the plant is automatic, unless the power
/// plant is equivalent to the chosen plan or one is already under
/// construction. As in the original, only the ordinary entry is gated by
/// `isBuildable`, so a priority entry (and a power plant with no rebuilds
/// left) can still be chosen. The built, location, dozer, money,
/// technology, rebuild-delay and rebuild-hole checks stay with the caller.
pub fn choose_skirmish_build_entry(
    entries: &[BuildListInfo],
    things: &ThingFactory,
    under_powered: bool,
    power_under_construction: bool,
    is_built: impl Fn(usize) -> bool,
    is_safe: impl Fn(usize) -> bool,
    mut dozer_can_build: impl FnMut(usize, Option<usize>) -> io::Result<Option<bool>>,
) -> io::Result<Option<usize>> {
    let mut chosen: Option<(usize, usize)> = None;
    let mut is_priority = false;
    let mut power: Option<(usize, usize)> = None;
    for (index, entry) in entries.iter().enumerate() {
        if entry.template_name.is_empty() {
            continue;
        }
        let Some(plan) = things.find_index(&entry.template_name) else {
            continue;
        };
        if is_built(index) {
            continue;
        }
        if !is_safe(index) {
            continue;
        }
        if entry.priority_build && !is_priority {
            chosen = Some((index, plan));
            is_priority = true;
        }
        let template = &things.templates[plan];
        if power.is_none()
            && kind_of!(template, "FS_POWER")
            && !kind_of!(template, "CASH_GENERATOR")
            && (under_powered || entry.automatically_build)
        {
            power = Some((index, plan));
        }
        if !entry.automatically_build {
            continue;
        }
        // The original asks `canMakeUnit(dozer, bldgPlan)`: whether the
        // entry's dozer can make the plan chosen so far, not the entry's own
        // (`reference/ea-AISkirmishPlayer.cpp:224-237`). With none chosen
        // yet that is `CANMAKE_NO_PREREQ`, so an ordinary entry is only
        // taken after a priority one, which it then leaves in place.
        let Some(can_build) = dozer_can_build(index, chosen.map(|(_, plan)| plan))? else {
            continue;
        };
        if !can_build {
            continue;
        }
        if chosen.is_none() && (entry.num_rebuilds > 0 || entry.num_rebuilds == UNLIMITED_REBUILDS)
        {
            chosen = Some((index, plan));
        }
    }
    if let Some((power, power_plan)) = power {
        if !power_under_construction
            && chosen.is_none_or(|(_, plan)| !plans_equivalent(things, power_plan, plan))
        {
            return Ok(Some(power));
        }
    }
    Ok(chosen.map(|(index, _)| index))
}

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

/// Whether the AI module is a worker's (`WorkerAIUpdate`), whose
/// `internalCancelTask` differs from the dozer's.
pub(crate) fn is_worker_ai(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    ctx.things.templates[list.objects[object].template].behavior_modules[i]
        .name
        .as_slice()
        == b"WorkerAIUpdate"
}

/// The stop `internalCancelTask` issues once it has cleared a task: a
/// worker moves to where it stands (`aiMoveToPosition(getPosition(),
/// CMD_FROM_AI)`), a dozer idles (`aiIdle(CMD_FROM_AI)`).
fn stop_cancelled_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if is_worker_ai(list, ctx, object, module) {
        let position = list.objects[object].position;
        ai_move_to_position(list, ctx, object, module, position, CommandSource::Ai)
    } else {
        ai_idle(list, ctx, object)
    }
}

/// Which `DozerTask` the primary machine's current state is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskKind {
    Build,
    Repair,
}

impl TaskKind {
    fn primary(self, action: DozerAction) -> DozerPrimary {
        match self {
            TaskKind::Build => DozerPrimary::Build(action),
            TaskKind::Repair => DozerPrimary::Repair(action),
        }
    }
}

/// The task kind of the primary machine's current state.
fn current_kind(list: &ObjectList, object: usize, module: usize) -> Option<TaskKind> {
    match dozer(list, object, module).primary {
        DozerPrimary::Idle => None,
        DozerPrimary::Build(_) => Some(TaskKind::Build),
        DozerPrimary::Repair(_) => Some(TaskKind::Repair),
    }
}

/// A task's target and start, action and end dock points.
type TaskData = (ObjectId, [f32; 3], [f32; 3], [f32; 3]);

/// The task's target and dock points, without its order frame.
fn task_data(list: &ObjectList, object: usize, module: usize, kind: TaskKind) -> Option<TaskData> {
    let d = dozer(list, object, module);
    let task = match kind {
        TaskKind::Build => d.build_task.as_ref(),
        TaskKind::Repair => d.repair_task.as_ref(),
    }?;
    Some((
        task.target,
        task.dock_start,
        task.dock_action,
        task.dock_end,
    ))
}

fn clear_task(list: &mut ObjectList, object: usize, module: usize, kind: TaskKind) {
    match kind {
        TaskKind::Build => dozer_mut(list, object, module).build_task = None,
        TaskKind::Repair => dozer_mut(list, object, module).repair_task = None,
    }
}

/// Whether the dozer has a current task (`getCurrentTask`).
pub(crate) fn has_current_task(list: &ObjectList, object: usize, module: usize) -> bool {
    dozer(list, object, module).primary != DozerPrimary::Idle
}

/// `DozerPrimaryStateMachine::updateStateMachine`: validate the current
/// task, then the current state's update and its transitions.
pub(crate) fn update_primary(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    repair_rate: f32,
    bored_time: f32,
    bored_range: f32,
) -> io::Result<()> {
    validate_repair_task(list, ctx, object, module)?;
    if has_current_task(list, object, module) {
        return update_action(list, ctx, object, module, repair_rate);
    }
    primary_idle(list, ctx, object, module, bored_time, bored_range)?;
    check_idle_transitions(list, object, module);
    Ok(())
}

/// The current task checked against `canRepairObject`: a repair whose
/// target was deleted, died, or is now otherwise unreparable is cancelled,
/// resetting the machine before its update runs. A repair already completed
/// has no target, which `canRepairObject` refuses as well
/// (`ea-WorkerAIUpdate.cpp:284-299`, `ea-DozerAIUpdate.cpp:1600-1617`).
fn validate_repair_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if current_kind(list, object, module) != Some(TaskKind::Repair) {
        return Ok(());
    }
    let target = task_data(list, object, module, TaskKind::Repair).map(|task| task.0);
    let valid = target
        .and_then(|target| list.find(target))
        .is_some_and(|target| can_repair_object(list, ctx, object, target));
    if !valid {
        cancel_task(list, ctx, object, module, TaskKind::Repair)?;
    }
    Ok(())
}

/// The idle state's transition: idle, the most recent command is to build
/// or repair, in that order on a tie (a command of frame 0 is never the
/// most recent). It runs the idle state's `onExit` and
/// `DozerActionState`'s `onEnter`, resetting its action machine.
pub(crate) fn check_idle_transitions(list: &mut ObjectList, object: usize, module: usize) {
    if !crate::ai::is_idle_now(list, object, module) {
        return;
    }
    let Some(kind) = most_recent_task(list, object, module) else {
        return;
    };
    let d = dozer_mut(list, object, module);
    if d.is_marked_as_idle {
        d.idle_player_number = -1;
        d.is_marked_as_idle = false;
    }
    d.primary = kind.primary(DozerAction::PickActionPos);
}

/// `getMostRecentCommand`: the pending task with the greatest order frame,
/// the build first on a tie.
fn most_recent_task(list: &ObjectList, object: usize, module: usize) -> Option<TaskKind> {
    let d = dozer(list, object, module);
    let mut most_recent = None;
    let mut most_frame = 0;
    if let Some(task) = &d.build_task {
        if task.order_frame > most_frame {
            most_frame = task.order_frame;
            most_recent = Some(TaskKind::Build);
        }
    }
    if let Some(task) = &d.repair_task {
        if task.order_frame > most_frame {
            most_recent = Some(TaskKind::Repair);
        }
    }
    most_recent
}

/// `DozerAIUpdate::getBoredRange`: a computer player's dozer looks
/// `AIDozerBoredRadiusModifier` times as far. `WorkerAIUpdate::getBoredRange`
/// is the module's range alone, so a worker passes that instead.
pub(crate) fn dozer_bored_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    bored_range: f32,
) -> f32 {
    let player = controlling_player(list, ctx, object);
    if ctx.players.players[player].player_type == PlayerType::Computer {
        ctx.ai_data.ai_dozer_bored_radius_modifier * bored_range
    } else {
        bored_range
    }
}

/// `DozerPrimaryIdleState::update`: with the AI idle, listed as an idle
/// worker once; busy, taken off the list, its idle time starting again.
/// Bored after the bored time with nothing pending, it looks for something
/// to repair and issues it as from the AI, then for a mine to clear.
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
    let newly_marked = {
        let o = &mut list.objects[object];
        let ModuleState::Ai(ai) = &mut o.modules[module].state else {
            unreachable!("an AI module");
        };
        let ai_idle = ai.is_idle();
        let idle = ai.dozer.as_mut().expect("a dozer's primary machine");
        let newly_marked = ai_idle && !idle.is_marked_as_idle;
        if newly_marked {
            idle.idle_player_number = player;
            idle.is_marked_as_idle = true;
        }
        if idle.is_marked_as_idle && !ai_idle {
            idle.idle_player_number = -1;
            idle.is_marked_as_idle = false;
        }
        if !ai_idle {
            idle.idle_too_long_timestamp = now;
        }
        newly_marked
    };
    if newly_marked {
        set_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
    }
    let no_task = {
        let idle = dozer(list, object, module);
        idle.build_task.is_none() && idle.repair_task.is_none()
    };
    if now.wrapping_sub(dozer(list, object, module).idle_too_long_timestamp) as f32 > bored_time
        && no_task
    {
        dozer_mut(list, object, module).idle_too_long_timestamp = now;
        if let Some(target) = find_object_to_repair(list, ctx, object, bored_range)? {
            // `aiRepair(target, CMD_FROM_AI)` through `privateRepair`.
            private_repair(list, ctx, object, target)?;
            return Ok(());
        }
        set_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
        if let Some(mine) = find_mine(list, ctx, object, bored_range)? {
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
            && kind_of!(thing, "STRUCTURE")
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

/// `DozerAIUpdate::privateRepair` (and the worker's): the shared
/// `AIPlayer` repair entry point. The idle dozer uses it directly; it is
/// public so a repair can be ordered without the AI queue. Retail's
/// `canRepairObject` rejects bridges and bridge towers, so ordering
/// either here is a no-op.
pub fn private_repair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    dozer: usize,
    target: usize,
) -> io::Result<()> {
    ai_private_repair(list, ctx, dozer, target)
}

/// `ActionManager::canRepairObject`, from the AI: no enemy's, dead,
/// bridge, rebuild hole, or thing being built; a dozer on a structure
/// short of full health that its human player can see, and not from
/// inside a transport. The bridge and bridge-tower rejection is retail
/// 1.04's: both the EA and community `ActionManager` keep the explicit
/// `KINDOF_BRIDGE`/`KINDOF_BRIDGE_TOWER` check because bridge repair was
/// cut on 12/12/02, so a destroyed bridge must stay unrepairable here.
pub(crate) fn can_repair_object(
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
        && !kind_of!(thing, "BRIDGE")
        && !kind_of!(thing, "BRIDGE_TOWER")
        && (me.status | it.status) & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
        && !kind_of!(thing, "REBUILD_HOLE")
        && kind_of!(&ctx.things.templates[me.template], "DOZER")
        && kind_of!(thing, "STRUCTURE")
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
    set_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
    check_idle_transitions(list, object, module);
}

/// The default arm of `DozerAIUpdate::aiDoCommand` and
/// `WorkerAIUpdate::aiDoCommand` for a player's command, before the base
/// command: `cancelTask(getCurrentTask())` and `resetToDefaultState`. The
/// reset enters the idle state but checks no transitions; the machine's
/// next update does, once the command has made the AI busy.
pub(crate) fn player_command_cancels_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if let Some(kind) = current_kind(list, object, module) {
        clear_task(list, object, module, kind);
        stop_cancelled_task(list, ctx, object, module)?;
    }
    let now = ctx.frame;
    let d = dozer_mut(list, object, module);
    d.primary = DozerPrimary::Idle;
    d.goal = INVALID_ID;
    d.idle_too_long_timestamp = now;
    d.is_marked_as_idle = false;
    set_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
    Ok(())
}

/// `cancelTask(DOZER_TASK_BUILD)`, if it is pending: `internalCancelTask`,
/// which stops the AI the way its kind does (a worker moves to where it
/// stands, a dozer idles), and the machine's reset. The task to go back to
/// is the original's only for a player's commands.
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
    stop_cancelled_task(list, ctx, object, module)?;
    enter_primary_idle(list, ctx, object, module);
    Ok(())
}

/// `cancelTask(DOZER_TASK_REPAIR)`, if it is pending: `internalCancelTask`,
/// which stops the AI the way its kind does (a worker moves to where it
/// stands, a dozer idles), and the machine's reset.
pub(crate) fn cancel_repair_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let module = ai_module(list, object).expect("a dozer's AI");
    if dozer(list, object, module).repair_task.is_none() {
        return Ok(());
    }
    dozer_mut(list, object, module).repair_task = None;
    stop_cancelled_task(list, ctx, object, module)?;
    enter_primary_idle(list, ctx, object, module);
    Ok(())
}

/// `for (task = DOZER_TASK_FIRST; task < DOZER_NUM_TASKS; ++task)
/// cancelTask(task)` with no pending check, as a hijacking does
/// (`ea-ConvertToHijackedVehicleCrateCollide.cpp:179-185`). Each of the
/// build, repair and fortify tasks runs `internalCancelTask`, whose
/// `internalTaskCompleteOrCancelled` clears `ACTIVELY_CONSTRUCTING` for a
/// build or a repair and which ends with `aiIdle(CMD_FROM_AI)` (a worker
/// moves to where it stands) whether or not the task was pending, and then
/// the primary machine resets (`ea-DozerAIUpdate.cpp:2040-2049, 2117-2141`).
pub(crate) fn cancel_every_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let module = ai_module(list, object).expect("a dozer's AI");
    // The fortify task is not ported: it is never pending, and its
    // `internalTaskCompleteOrCancelled` does nothing.
    for kind in [Some(TaskKind::Build), Some(TaskKind::Repair), None] {
        if let Some(kind) = kind {
            clear_task(list, object, module, kind);
            list.objects[object].module_conditions &= !condition_bit("ACTIVELY_CONSTRUCTING");
        }
        stop_cancelled_task(list, ctx, object, module)?;
        enter_primary_idle(list, ctx, object, module);
    }
    Ok(())
}

/// `cancelTask(task)` itself, which asks nothing of the task: its
/// `internalCancelTask` clears the task and stops the AI the way its kind
/// does (a worker moves to where it stands, a dozer idles), and the primary
/// machine resets (`ea-WorkerAIUpdate.cpp:697-706, 774-801`,
/// `ea-DozerAIUpdate.cpp:2040-2049, 2117-2141`). A task the machine still
/// runs after `internalTaskComplete` cleared it, as when another dozer
/// became its target's sole healer, is cancelled in full all the same.
fn cancel_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    kind: TaskKind,
) -> io::Result<()> {
    clear_task(list, object, module, kind);
    stop_cancelled_task(list, ctx, object, module)?;
    enter_primary_idle(list, ctx, object, module);
    Ok(())
}

/// `cancelTask(getCurrentTask())`: the task the primary machine is running
/// is cancelled, whichever it is, even one whose data is already cleared.
/// A pending task it is not running stays.
pub(crate) fn cancel_current_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let module = ai_module(list, object).expect("a dozer's AI");
    match current_kind(list, object, module) {
        Some(kind) => cancel_task(list, ctx, object, module, kind),
        None => Ok(()),
    }
}

/// `Object::onDisabledEdge`'s dozer step for an object becoming disabled:
/// a dozer or worker (`getDozerAIInterface`) with a current task cancels
/// it (`ea-Object.cpp:3820-3826`).
pub(crate) fn disabled_cancels_current_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let Some(module) = ai_module(list, object) else {
        return Ok(());
    };
    if ai(list, object, module).dozer.is_none() || !has_current_task(list, object, module) {
        return Ok(());
    }
    cancel_current_task(list, ctx, object)
}

/// `DozerPrimaryStateMachine::resetToDefaultState`: the current state's
/// exit, the idle state's entry, and its transitions.
pub(crate) fn reset_primary_machine(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) {
    let module = ai_module(list, object).expect("a dozer's AI");
    enter_primary_idle(list, ctx, object, module);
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
    if !kind_of!(thing, "DOZER")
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
fn task_complete_build(list: &mut ObjectList, object: usize, module: usize) {
    dozer_mut(list, object, module).build_task = None;
}

/// `internalTaskComplete(DOZER_TASK_REPAIR)`.
fn task_complete_repair(list: &mut ObjectList, object: usize, module: usize) {
    dozer_mut(list, object, module).repair_task = None;
}

/// `DozerActionStateMachine::updateStateMachine`, the current task's: each
/// state's update and transition. Its end, either way, is the primary
/// machine's return to idle.
fn update_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    repair_rate: f32,
) -> io::Result<()> {
    let kind = current_kind(list, object, module).expect("a dozer's task");
    let action = match dozer(list, object, module).primary {
        DozerPrimary::Build(action) | DozerPrimary::Repair(action) => action,
        DozerPrimary::Idle => unreachable!("a dozer's task"),
    };
    match action {
        DozerAction::PickActionPos => pick_action_position(list, ctx, object, module),
        DozerAction::MoveToActionPos => {
            move_to_action_position(list, ctx, object, module);
            Ok(())
        }
        DozerAction::SelectBuildDock
        | DozerAction::MovingToBuildDock
        | DozerAction::BuildAtDock
        | DozerAction::RepairAtDock => {
            if !do_action(list, ctx, object, module, kind, repair_rate)? {
                return Ok(());
            }
            enter_primary_idle(list, ctx, object, module);
            Ok(())
        }
    }
}

/// `DozerActionPickActionPosState::update`: with its target gone, the
/// task is cancelled (`cancelTask`, which stops the AI the way its kind
/// does and resets the primary machine). Otherwise it heads for the task's
/// start, ignoring the target as an obstacle.
fn pick_action_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let kind = current_kind(list, object, module).expect("a dozer's task");
    let task = task_data(list, object, module, kind);
    let goal = task.and_then(|task| list.find(task.0));
    let Some((task, goal)) = task.zip(goal) else {
        // `cancelTask(m_task)`: `internalCancelTask` stops the AI the way
        // its kind does (a worker moves to where it stands, a dozer
        // idles), then the primary machine resets to idle.  The original
        // does not merely clear the task here; 05-01-50's worker 426
        // needs the worker's move-to-self order at frame 5129
        // (`ea-WorkerAIUpdate.cpp:774-801`, `ea-DozerAIUpdate.cpp:175-185`).
        return cancel_task(list, ctx, object, module, kind);
    };
    let goal_id = list.objects[goal].id;
    let (_, start, _, _) = task;
    let d = dozer_mut(list, object, module);
    d.goal = goal_id;
    d.goal_position = start;
    d.primary = kind.primary(DozerAction::MoveToActionPos);
    ai_mut(list, object, module).ignore_obstacle = goal_id;
    ai_move_to_position(list, ctx, object, module, start, CommandSource::Ai)
}

/// `DozerActionMoveToActionPosState::update`: with no goal, or another
/// builder of it or another repairer of it (either of which ends the
/// task), or idle while not yet close enough, it picks again; close
/// enough, it works.
fn move_to_action_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let kind = current_kind(list, object, module).expect("a dozer's task");
    let d = dozer(list, object, module);
    let (goal, position) = (d.goal, d.goal_position);
    let Some(goal) = list.find(goal) else {
        // A failure goes back to picking, which finds the target gone.
        dozer_mut(list, object, module).primary = kind.primary(DozerAction::PickActionPos);
        return;
    };
    let id = list.objects[object].id;
    if kind == TaskKind::Repair {
        // Someone else is the target's sole healing benefactor now.
        let benefactor = get_sole_healing_benefactor(list, ctx, goal);
        if benefactor != INVALID_ID && benefactor != id {
            clear_task(list, object, module, kind);
            let d = dozer_mut(list, object, module);
            d.goal = INVALID_ID;
            d.primary = kind.primary(DozerAction::PickActionPos);
            return;
        }
    }
    if kind == TaskKind::Build && list.objects[goal].builder != id {
        // Failure goes back to picking, with no task to find a target by.
        task_complete_build(list, object, module);
        let d = dozer_mut(list, object, module);
        d.goal = INVALID_ID;
        d.primary = kind.primary(DozerAction::PickActionPos);
        return;
    }
    let (_, dist_sqr) = boundary_distance_2d_from(list, position, object, f32::MAX);
    const SLOP: f32 = 15.0;
    let allowable =
        MIN_ACTION_TOLERANCE.max(bounding_sphere_radius(&list.objects[object].geometry) + SLOP);
    if dist_sqr <= allowable * allowable {
        if kind == TaskKind::Build {
            // No longer awaiting construction: being constructed, even
            // while the percent is still zero (the dozer has yet to reach
            // its dock point), so the drawable shows the built model and
            // its bones (ea-DozerAIUpdate.cpp:349-362).
            let o = &mut list.objects[goal];
            o.module_conditions = (o.module_conditions & !condition_bit("AWAITING_CONSTRUCTION"))
                | condition_bit("PARTIALLY_CONSTRUCTED")
                | condition_bit("ACTIVELY_BEING_CONSTRUCTED");
        }
        let action = match kind {
            TaskKind::Build => DozerAction::SelectBuildDock,
            TaskKind::Repair => DozerAction::RepairAtDock,
        };
        dozer_mut(list, object, module).primary = kind.primary(action);
        return;
    }
    if crate::ai::is_idle_now(list, object, module) {
        dozer_mut(list, object, module).primary = kind.primary(DozerAction::PickActionPos);
    }
}

/// `DozerActionDoActionState::update`: build and repair share the state,
/// but only a build has the extra dock movement and builder bookkeeping.
/// True when the machine has ended.
fn do_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    kind: TaskKind,
    repair_rate: f32,
) -> io::Result<bool> {
    let goal = dozer(list, object, module).goal;
    let Some(goal) = list.find(goal) else {
        return Ok(true);
    };
    if list.objects[object].disabled_mask & DISABLED_UNMANNED != 0 {
        return Ok(true);
    }
    match kind {
        TaskKind::Build => do_build_action(list, ctx, object, module, goal),
        TaskKind::Repair => do_repair_action(list, ctx, object, module, goal, repair_rate),
    }
}

/// The build arm: to the dock point, then each frame the structure gains
/// its share of percent and health and has this builder, until it is
/// finished. While it works it clears no mines.
fn do_build_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
) -> io::Result<bool> {
    if controlling_player(list, ctx, object) != controlling_player(list, ctx, goal) {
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
    if action == DozerAction::MovingToBuildDock && crate::ai::is_idle_now(list, object, module) {
        action = DozerAction::BuildAtDock;
        // `startBuildingSound` with the site's `UnderConstruction` sound,
        // following the site; the client keeps the handle.
        let site = &list.objects[goal];
        if let Some(event) = ctx.things.templates[site.template]
            .per_unit_sounds
            .get(&b"UnderConstruction"[..])
        {
            let event = crate::fx_events::FxEvent::HeldSoundStart {
                holder: list.objects[object].id,
                slot: crate::fx_events::HeldSound::Building,
                event: event.clone(),
                object: site.id,
                unless_playing: false,
            };
            list.fx_events.push(event);
        }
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
        // Construction adds positive health, which is never rubble.
        let _ = internal_change_health(&mut list.objects[goal], thing, &ctx.body, health);
        let id = list.objects[object].id;
        list.objects[goal].producer = id;
        list.objects[goal].builder = id;
        if list.objects[goal].construction_percent >= 100.0 {
            // `finishBuildingSound`, once the status is cleared.
            let holder = list.objects[object].id;
            list.fx_events
                .push(crate::fx_events::FxEvent::HeldSoundStop {
                    holder,
                    slot: crate::fx_events::HeldSound::Building,
                });
            finish_structure(list, ctx, object, module, goal, player)?;
            set_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
            return Ok(true);
        }
    }
    clear_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
    Ok(false)
}

/// The repair arm: full health completes; otherwise the target gains
/// `maxHealth * repairRate / 30` this frame through its sole healing
/// benefactor for this frame and the next. Rejected healing completes to
/// failure, dropping the task.
fn do_repair_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    repair_rate: f32,
) -> io::Result<bool> {
    let health = health(&list.objects[goal]);
    let max = max_health(&list.objects[goal]);
    if health == max {
        task_complete_repair(list, object, module);
        set_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
        return Ok(true);
    }
    // Retail multiplies by the rounded reciprocal `1.0f/30` instead of
    // dividing (0x6894d5-0x6894e1).
    let amount = max * repair_rate * (1.0 / LOGICFRAMES_PER_SECOND);
    // `attemptHealingFromSoleBenefactor(health, dozer, 2)`: this frame and
    // the next.
    if !attempt_healing_from_sole_benefactor(list, ctx, goal, amount, object, 2)? {
        task_complete_repair(list, object, module);
        set_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
        return Ok(true);
    }
    clear_weapon_set_flag(list, ctx, object, WEAPONSET_MINE_CLEARING_DETAIL);
    Ok(false)
}

/// The structure's completion, in `DozerActionDoActionState::update` and
/// `Player::onStructureConstructionComplete`: its footprint made anew, its
/// power counting, the AI told, the create modules' `onBuildComplete`, the
/// partition's and the upgrade modules' turn; the dozer moves off to its
/// end point and may clear mines.
fn finish_structure(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    player: usize,
) -> io::Result<()> {
    crate::object::finish_structure_construction(list, ctx, goal)?;
    // `Player::onStructureConstructionComplete` first tells the script
    // engine the object counts changed now that the structure is real
    // (`reference/checkouts/community/GeneralsMD/Code/GameEngine/Source/
    // Common/RTS/Player.cpp:1632-1636`), which re-evaluates conditions that
    // were cached while it was still under construction.
    list.frame_object_count_changed = ctx.frame;
    remove_object_from_pathfind_map(list, ctx, goal)?;
    add_object_to_pathfind_map(list, ctx, goal);
    let rebuild = crate::score_keeper::is_rebuild_worker(list, object);
    crate::score_keeper::structure_completed(list, ctx, player, goal, rebuild);
    crate::academy::record_production(list, ctx, player, goal);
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
    task_complete_build(list, object, module);
    Ok(())
}
