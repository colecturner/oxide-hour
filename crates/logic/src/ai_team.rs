// Based on EA's AIPlayer.cpp, AISkirmishPlayer.cpp and Team.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIPlayer`'s team building: what a computer player chooses to build and
//! recruit, the units it queues for each team, and how a finished team goes
//! from the build queue to the ready queue and becomes active.

use crate::ai::moving::{ai_follow_path, ai_move_to_position, exit_state_to_clear};
use crate::ai_player::{
    base_center, calc_cost_to_build, find_factory, start_training, TeamInQueue, WorkOrder,
};
use crate::capture::set_team;
use crate::contain::is_equivalent_to;
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{
    AiStateId, CommandSource, ModuleState, IDLE_COUNTDOWN_DELAY, LOCOMOTORSET_NORMAL,
};
use crate::object::{NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use crate::pathfind::{ai_module, PATHFIND_CELL_SIZE_F};
use crate::player::{AiKind, Relationship, DIFFICULTY_EASY, DIFFICULTY_HARD, DIFFICULTY_NORMAL};
use crate::script_engine::{
    engine, evaluate_conditions_for_player, execute_actions, find_script_by_name,
    friend_execute_action, notify_of_team_destruction,
};
use crate::spawn::choose_locomotor_set;
use crate::team::MAX_GENERIC_SCRIPTS;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::ModuleData;
use iron_dunes_map::script::Script;
use std::io;
use std::rc::Rc;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: i32 = 30;
/// `SUPPLY_CENTER_CLOSE_DIST`.
const SUPPLY_CENTER_CLOSE_DIST: f32 = 20.0 * PATHFIND_CELL_SIZE_F;
/// `DISABLED_HELD`.
const DISABLED_HELD: u32 = 1 << 3;
/// `OBJECT_STATUS_DESTROYED`.
const OBJECT_STATUS_DESTROYED: u128 = crate::object::OBJECT_STATUS_DESTROYED;

fn ai_of<'a>(
    ctx: &'a mut NewObjectContext<'_>,
    player: usize,
) -> &'a mut crate::ai_player::AiPlayer {
    ctx.players.players[player]
        .ai
        .as_mut()
        .expect("a computer player")
}

fn is_skirmish(ctx: &NewObjectContext<'_>, player: usize) -> bool {
    ctx.players.players[player]
        .ai
        .as_ref()
        .is_some_and(|ai| ai.kind == AiKind::Skirmish)
}

fn proto_of(ctx: &NewObjectContext<'_>, team: usize) -> usize {
    ctx.teams.teams[team].prototype
}

/// `TeamPrototype::evaluateProductionCondition`: no script, or one not of the
/// player's difficulty, is false for good; the rest is the script's
/// conditions, as often as it asks (`reference/ea-Team.cpp`, the
/// difficulty switch of `evaluateProductionCondition`).
fn evaluate_production_condition(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    proto: usize,
) -> io::Result<bool> {
    if ctx.teams.prototypes[proto].production_condition_always_false || list.scripts.is_none() {
        return Ok(false);
    }
    let owner = ctx.teams.prototypes[proto].owner;
    if let Some(script) = ctx.teams.prototypes[proto]
        .production_condition_script
        .clone()
    {
        if ctx.frame < ctx.teams.prototypes[proto].production_condition_frame {
            return Ok(false);
        }
        let delay = script.delay_evaluation_seconds;
        if delay > 0 {
            ctx.teams.prototypes[proto].production_condition_frame =
                ctx.frame + delay as u32 * LOGICFRAMES_PER_SECOND as u32;
        }
        return evaluate_conditions_for_player(list, ctx, &script, owner);
    }
    let name = ctx.teams.prototypes[proto]
        .template
        .production_condition
        .clone();
    let global = list
        .scripts
        .as_ref()
        .map_or(DIFFICULTY_NORMAL, |e| e.global_difficulty);
    let difficulty = ctx.players.players[owner].get_player_difficulty(global);
    let script = (!name.is_empty())
        .then(|| find_script_by_name(list, &name))
        .flatten()
        .filter(|script| match difficulty {
            DIFFICULTY_EASY => script.easy,
            DIFFICULTY_NORMAL => script.normal,
            DIFFICULTY_HARD => script.hard,
            _ => true,
        });
    let Some(script) = script else {
        ctx.teams.prototypes[proto].production_condition_always_false = true;
        return Ok(false);
    };
    ctx.teams.prototypes[proto].production_condition_script = Some(script.clone());
    evaluate_conditions_for_player(list, ctx, &script, owner)
}

/// `AIPlayer::isPossibleToBuildTeam`: a factory for each kind of unit, and
/// enough money for the average team; then an idle one, if it must be. Whether
/// it may, and whether money was what stopped it.
fn is_possible_to_build_team(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    proto: usize,
    require_idle_factory: bool,
) -> (bool, bool) {
    let mut any_idle = false;
    let mut cost = 0i32;
    for unit in ctx.teams.prototypes[proto].template.units_info.clone() {
        let Some(thing) = ctx.things.find_index(&unit.unit_thing_name) else {
            continue;
        };
        let thing_cost = calc_cost_to_build(ctx, player, thing);
        if find_factory(list, ctx, player, thing, true).is_none() {
            return (false, false);
        }
        if find_factory(list, ctx, player, thing, false).is_some() {
            any_idle = true;
        }
        let average = (unit.max_units + unit.min_units) as f32 / 2.0;
        cost = (cost as f32 + thing_cost as f32 * average) as i32;
    }
    cost = (cost as f32 * ctx.ai_data.team_resources_to_build) as i32;
    if i64::from(ctx.players.players[player].money) < i64::from(cost) {
        return (false, true);
    }
    (any_idle || !require_idle_factory, false)
}

/// Whether `IRON_DUNES_DEBUG_AI` is set: the retail `DEBUG_LOG` of
/// `AIPlayer::isAGoodIdeaToBuildTeam` and `selectTeamToBuild`, for comparing
/// a replay against the oracle. Read once; off by default.
fn debug_ai() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("IRON_DUNES_DEBUG_AI").is_some())
}

fn debug_team_name(ctx: &NewObjectContext<'_>, proto: usize) -> String {
    String::from_utf8_lossy(&ctx.teams.prototypes[proto].name).into_owned()
}

/// `AIPlayer::isAGoodIdeaToBuildTeam`.
fn is_a_good_idea_to_build_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    proto: usize,
) -> io::Result<bool> {
    if !evaluate_production_condition(list, ctx, proto)? {
        if debug_ai() {
            eprintln!(
                "goodIdea {} {} condition false",
                ctx.frame,
                debug_team_name(ctx, proto)
            );
        }
        return Ok(false);
    }
    let (instances, max_instances, priority) = {
        let prototype = &ctx.teams.prototypes[proto];
        (
            prototype.instances.len(),
            prototype.template.max_instances,
            prototype.template.production_priority,
        )
    };
    if instances as i32 >= max_instances {
        if debug_ai() {
            eprintln!(
                "goodIdea {} {} max instances {}",
                ctx.frame,
                debug_team_name(ctx, proto),
                instances
            );
        }
        return Ok(false);
    }
    let building = ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a computer player")
        .team_build_queue
        .iter()
        .any(|team| proto_of(ctx, team.team) == proto);
    if building {
        if debug_ai() {
            eprintln!(
                "goodIdea {} {} already queued",
                ctx.frame,
                debug_team_name(ctx, proto)
            );
        }
        return Ok(false);
    }
    let (possible, need_money) = is_possible_to_build_team(list, ctx, player, proto, true);
    if !possible {
        if debug_ai() {
            eprintln!(
                "goodIdea {} {} not possible needMoney {}",
                ctx.frame,
                debug_team_name(ctx, proto),
                i32::from(need_money)
            );
        }
        return Ok(false);
    }
    if debug_ai() {
        eprintln!(
            "goodIdea {} {} yes priority {}",
            ctx.frame,
            debug_team_name(ctx, proto),
            priority
        );
    }
    Ok(true)
}

/// `Team::hasAnyUnits`.
fn has_any_units(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize) -> bool {
    ctx.teams.teams[team].members.iter().any(|&member| {
        let o = &list.objects[member];
        let thing = &ctx.things.templates[o.template];
        !o.effectively_dead
            && o.status & OBJECT_STATUS_DESTROYED == 0
            && !is_kind_of(thing, "STRUCTURE")
            && !is_kind_of(thing, "PROJECTILE")
            && !is_kind_of(thing, "MINE")
    })
}

/// `Team::hasAnyObjects`.
fn has_any_objects(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize) -> bool {
    ctx.teams.teams[team].members.iter().any(|&member| {
        let o = &list.objects[member];
        let thing = &ctx.things.templates[o.template];
        !o.effectively_dead
            && o.status & OBJECT_STATUS_DESTROYED == 0
            && !is_kind_of(thing, "PROJECTILE")
            && !is_kind_of(thing, "INERT")
            && !is_kind_of(thing, "MINE")
    })
}

/// `Team::tryToRecruit`: the last object in the game's order (newest first),
/// of this kind or one of its build variations and this player's, on an active
/// team of lower priority that may be recruited from, and not held. The first
/// from the default team found starts the search whatever its distance; after
/// that, the nearest to the home within the distance.
fn try_to_recruit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    team: usize,
    thing: usize,
    home: [f32; 3],
    max_dist: f32,
) -> Option<usize> {
    let proto = proto_of(ctx, team);
    let player = ctx.teams.prototypes[proto].owner;
    let default_team = ctx.players.players[player].default_team;
    let priority = ctx.teams.prototypes[proto].template.production_priority;
    let mut dist_sqr = max_dist * max_dist;
    let mut recruit = None;
    let variations = &ctx.things.templates[thing].build_variations;
    let slots: Vec<usize> = list.slots().collect();
    for object in slots.into_iter().rev() {
        if !list.is_live(object) {
            continue;
        }
        let o = &list.objects[object];
        let their_name = &ctx.things.templates[o.template].name;
        if !is_equivalent_to(ctx, thing, o.template)
            && !variations
                .iter()
                .any(|v| v.eq_ignore_ascii_case(their_name))
        {
            continue;
        }
        if controlling_player(list, ctx, object) != player {
            continue;
        }
        let their_team = &ctx.teams.teams[o.team];
        let is_default = default_team == Some(o.team);
        let template = &ctx.teams.prototypes[their_team.prototype].template;
        if !their_team.active || template.production_priority >= priority {
            continue;
        }
        let recruitable = their_team
            .recruitable
            .unwrap_or(is_default || template.is_ai_recruitable);
        if !recruitable {
            continue;
        }
        if let Some(module) = ai_module(list, object) {
            let ModuleState::Ai(state) = &o.modules[module].state else {
                unreachable!("an AI module");
            };
            if !state.is_recruitable {
                continue;
            }
        }
        if o.disabled_mask & DISABLED_HELD != 0 {
            continue;
        }
        let (dx, dy) = (home[0] - o.position[0], home[1] - o.position[1]);
        let distance = dx * dx + dy * dy;
        if is_default && recruit.is_none() {
            recruit = Some(object);
            dist_sqr = distance;
        }
        if distance > dist_sqr {
            continue;
        }
        dist_sqr = distance;
        recruit = Some(object);
    }
    recruit
}

/// `TeamFactory::createInactiveTeam` with the actions it runs for a team that
/// executes its production script's actions as it is made. Retail runs that
/// first action with no calling team (`ea-Team.cpp:335-365`), so an inactive
/// singleton's by-name lookup fails and the action cannot create a group yet;
/// `build_specific_ai_team` runs it again with the team.
pub(crate) fn create_inactive_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
) -> io::Result<Option<usize>> {
    let before = ctx.teams.actions_on_create.len();
    let team = ctx.teams.create_inactive_team(name, ctx.name_keys);
    ctx.teams.actions_on_create.truncate(before);
    if let Some(team) = team {
        run_production_actions_on_create(list, ctx, team)?;
    }
    Ok(team)
}

/// The production-condition script a team runs as its actions, if it has one.
fn production_action_script(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    team: usize,
) -> Option<Rc<Script>> {
    let template = &ctx.teams.prototypes[proto_of(ctx, team)].template;
    if !template.execute_actions || list.scripts.is_none() {
        return None;
    }
    let name = template.production_condition.clone();
    find_script_by_name(list, &name).filter(|s| !s.actions.is_empty())
}

/// The script of the team's production condition runs its actions for the
/// team, when the team's template says so. Whether it has any.
fn run_production_actions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
) -> io::Result<bool> {
    let Some(script) = production_action_script(list, ctx, team) else {
        return Ok(false);
    };
    friend_execute_action(list, ctx, &script.actions, team)?;
    Ok(true)
}

/// `TeamFactory::createInactiveTeam`'s action run: retail calls
/// `friend_executeAction(script->getAction())` with no calling team, leaving
/// `m_callingTeam` and `m_currentPlayer` null (`ea-ScriptEngine.cpp:
/// 7075-7087`). A team-name action therefore cannot see a singleton that is
/// still inactive (`ScriptEngine::getTeamNamed`), which is why the first run
/// creates no AIGroup.
fn run_production_actions_on_create(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
) -> io::Result<bool> {
    let Some(script) = production_action_script(list, ctx, team) else {
        return Ok(false);
    };
    let saved = (engine(list).calling_team, engine(list).current_player);
    {
        let e = engine(list);
        e.calling_team = None;
        e.current_player = None;
    }
    let result = execute_actions(list, ctx, &script.actions);
    let e = engine(list);
    (e.calling_team, e.current_player) = saved;
    result?;
    Ok(true)
}

/// `AIPlayer::buildSpecificAITeam`: not with units disabled, nor a singleton
/// a script wants again while it stands, nor without factories (too little
/// money still queues). Orders for required units come before optional ones,
/// each latest first. A priority team goes to the queue's front.
pub fn build_specific_ai_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    proto: usize,
    priority_build: bool,
) -> io::Result<()> {
    if !ctx.players.players[player].can_build_units {
        return Ok(());
    }
    if priority_build && ctx.teams.prototypes[proto].is_singleton {
        let singleton = ctx.teams.prototypes[proto].instances.first().copied();
        if singleton.is_some_and(|team| has_any_objects(list, ctx, team)) {
            return Ok(());
        }
    }
    let (possible, need_money) = is_possible_to_build_team(list, ctx, player, proto, false);
    if !possible && !need_money {
        return Ok(());
    }
    let mut orders = Vec::new();
    for unit in &ctx.teams.prototypes[proto].template.units_info {
        let Some(thing) = ctx.things.find_index(&unit.unit_thing_name) else {
            continue;
        };
        let count = unit.max_units - unit.min_units;
        if count > 0 {
            orders.insert(
                0,
                WorkOrder {
                    thing,
                    factory: INVALID_ID,
                    num_required: count,
                    ..WorkOrder::default()
                },
            );
        }
    }
    for unit in &ctx.teams.prototypes[proto].template.units_info {
        let Some(thing) = ctx.things.find_index(&unit.unit_thing_name) else {
            continue;
        };
        orders.insert(
            0,
            WorkOrder {
                thing,
                factory: INVALID_ID,
                num_required: unit.min_units,
                required: true,
                ..WorkOrder::default()
            },
        );
    }
    if orders.is_empty() {
        return Ok(());
    }
    let name = ctx.teams.prototypes[proto].name.clone();
    let Some(team) = create_inactive_team(list, ctx, &name)? else {
        return Ok(());
    };
    let frame_started = ctx.frame;
    let entry = TeamInQueue {
        work_orders: orders,
        priority_build,
        frame_started,
        team,
        ..TeamInQueue::default()
    };
    let ai = ai_of(ctx, player);
    if priority_build {
        ai.team_build_queue.insert(0, entry);
    } else {
        ai.team_build_queue.push(entry);
    }
    ai.team_delay = 0;
    run_production_actions(list, ctx, team)?;
    Ok(())
}

/// `AIPlayer::recruitSpecificAITeam`: as many as it wants of what lies within
/// the radius of its home (or anywhere, for less than one) go there at once,
/// and it is ready; with none, it disbands.
pub fn recruit_specific_ai_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    proto: usize,
    radius: f32,
) -> io::Result<()> {
    let radius = if radius < 1.0 { 99999.0 } else { radius };
    if ctx.teams.prototypes[proto].is_singleton {
        let singleton = ctx.teams.prototypes[proto].instances.first().copied();
        if singleton.is_some_and(|team| has_any_objects(list, ctx, team)) {
            return Ok(());
        }
    }
    let name = ctx.teams.prototypes[proto].name.clone();
    let Some(team) = create_inactive_team(list, ctx, &name)? else {
        return Ok(());
    };
    let template = ctx.teams.prototypes[proto].template.clone();
    let mut recruited = 0;
    for unit in &template.units_info {
        let Some(thing) = ctx.things.find_index(&unit.unit_thing_name) else {
            continue;
        };
        for _ in 0..unit.max_units.max(0) {
            let found = try_to_recruit(list, ctx, team, thing, template.home_location, radius);
            let Some(found) = found else {
                break;
            };
            recruited += 1;
            set_team(list, ctx, found, team)?;
            if let Some(module) = ai_module(list, found) {
                ai_move_to_position(
                    list,
                    ctx,
                    found,
                    module,
                    template.home_location,
                    CommandSource::Ai,
                )?;
            }
        }
    }
    if recruited > 0 {
        let frame_started = ctx.frame;
        ai_of(ctx, player).team_ready_queue.insert(
            0,
            TeamInQueue {
                frame_started,
                team,
                ..TeamInQueue::default()
            },
        );
    } else if !ctx.teams.prototypes[proto].is_singleton {
        delete_team_instance(list, ctx, team);
    }
    Ok(())
}

/// `Team::~Team` of a team with no members left: scripts and the computer
/// players forget it.
fn delete_team_instance(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) {
    notify_of_team_destruction(list, team);
    pre_team_destroy(ctx, team);
    let proto = proto_of(ctx, team);
    ctx.teams.prototypes[proto].instances.retain(|&t| t != team);
}

/// `AIPlayer::aiPreTeamDestroy` of every player.
pub(crate) fn pre_team_destroy(ctx: &mut NewObjectContext<'_>, team: usize) {
    for player in &mut ctx.players.players {
        if let Some(ai) = player.ai.as_mut() {
            ai.team_build_queue.retain(|queued| queued.team != team);
            ai.team_ready_queue.retain(|queued| queued.team != team);
        }
    }
}

/// `AIPlayer::selectTeamToReinforce`: the highest priority team above the
/// minimum that reinforces itself, not being built, with units left and short
/// of a kind a factory is free to make, recruits or queues one more.
fn select_team_to_reinforce(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    min_priority: i32,
) -> io::Result<bool> {
    let mut chosen = None;
    let mut cur_priority = min_priority;
    // `findFactory` can clear a lost factory's entry, so the walk holds
    // copies of the prototype lists rather than borrows.
    for proto in ctx.players.players[player].team_prototypes.clone() {
        let prototype = &ctx.teams.prototypes[proto];
        let busy = ctx.players.players[player]
            .ai
            .as_ref()
            .expect("a computer player")
            .team_build_queue
            .iter()
            .any(|team| proto_of(ctx, team.team) == proto);
        if busy
            || !prototype.template.automatically_reinforce
            || prototype.template.production_priority <= cur_priority
        {
            continue;
        }
        let priority = prototype.template.production_priority;
        let instances = prototype.instances.clone();
        let units_info = prototype.template.units_info.clone();
        for team in instances {
            if !has_any_units(list, ctx, team) {
                continue;
            }
            for unit in &units_info {
                if unit.max_units < 1 {
                    continue;
                }
                let Some(thing) = ctx.things.find_index(&unit.unit_thing_name) else {
                    continue;
                };
                let count = ctx.teams.teams[team]
                    .members
                    .iter()
                    .filter(|&&m| is_equivalent_to(ctx, list.objects[m].template, thing))
                    .count() as i32;
                if count < unit.max_units && find_factory(list, ctx, player, thing, false).is_some()
                {
                    chosen = Some((team, thing));
                    cur_priority = priority;
                }
            }
        }
    }
    let Some((team, thing)) = chosen else {
        return Ok(false);
    };
    let mut order = WorkOrder {
        thing,
        factory: INVALID_ID,
        num_required: 1,
        required: true,
        ..WorkOrder::default()
    };
    let mut origin = ctx.teams.prototypes[proto_of(ctx, team)]
        .template
        .home_location;
    if let Some(&first) = ctx.teams.teams[team].members.first() {
        origin = list.objects[first].position;
    }
    let max_recruit = ctx.ai_data.max_recruit_distance;
    let mut reinforcement_id = INVALID_ID;
    if let Some(unit) = try_to_recruit(list, ctx, team, thing, origin, max_recruit) {
        order.num_completed = 1;
        set_team(list, ctx, unit, team)?;
        reinforcement_id = list.objects[unit].id;
        if ai_module(list, unit).is_some() {
            crate::ai_player::ai_idle(list, ctx, unit)?;
        }
    } else {
        start_training(list, ctx, player, &mut order, false);
    }
    let frame_started = ctx.frame;
    let ai = ai_of(ctx, player);
    ai.team_build_queue.insert(
        0,
        TeamInQueue {
            work_orders: vec![order],
            reinforcement: true,
            reinforcement_id,
            frame_started,
            team,
            ..TeamInQueue::default()
        },
    );
    ai.team_delay = 0;
    Ok(true)
}

/// `AIPlayer::selectTeamToBuild`: a random one of the highest priority teams
/// worth building, unless a team above them wants reinforcing. The time to the
/// next is shorter for the poor and the wealthy.
fn select_team_to_build(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<bool> {
    const INVALID_PRIORITY: i32 = -99999;
    let mut hi_pri = INVALID_PRIORITY;
    let mut candidates = Vec::new();
    for proto in ctx.players.players[player].team_prototypes.clone() {
        if is_a_good_idea_to_build_team(list, ctx, player, proto)? {
            candidates.push(proto);
            hi_pri = hi_pri.max(ctx.teams.prototypes[proto].template.production_priority);
        }
    }
    if select_team_to_reinforce(list, ctx, player, hi_pri)? {
        return Ok(true);
    }
    if hi_pri == INVALID_PRIORITY {
        return Ok(false);
    }
    candidates.retain(|&proto| ctx.teams.prototypes[proto].template.production_priority == hi_pri);
    let which = ctx.random.inclusive_i32(0, candidates.len() as i32 - 1) as usize;
    if debug_ai() {
        eprintln!(
            "selectTeam {} count {} which {} hiPri {}",
            ctx.frame,
            candidates.len(),
            which,
            hi_pri
        );
    }
    let chosen = candidates[which];
    if debug_ai() {
        eprintln!(
            "selectTeam {} chose {}",
            ctx.frame,
            debug_team_name(ctx, chosen)
        );
    }
    build_specific_ai_team(list, ctx, player, chosen, false)?;
    let seconds = ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a computer player")
        .team_seconds
        .unwrap_or(ctx.ai_data.team_seconds as i32);
    let money = ctx.players.players[player].money;
    let (poor, wealthy) = (ctx.ai_data.resources_poor, ctx.ai_data.resources_wealthy);
    let (poor_mod, wealthy_mod) = (ctx.ai_data.team_poor_mod, ctx.ai_data.team_wealthy_mod);
    let mut timer = seconds * LOGICFRAMES_PER_SECOND;
    if i64::from(money) < i64::from(poor) {
        timer = (timer as f32 / poor_mod) as i32;
    } else if i64::from(money) > i64::from(wealthy) {
        timer = (timer as f32 / wealthy_mod) as i32;
    }
    let ai = ai_of(ctx, player);
    ai.ready_to_build_team = false;
    ai.team_timer = timer;
    Ok(true)
}

/// `WorkOrder::validateFactory`.
fn validate_factory(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    order: &mut WorkOrder,
) {
    if order.factory == INVALID_ID {
        return;
    }
    match list.find(order.factory) {
        Some(factory) if controlling_player(list, ctx, factory) == player => {}
        _ => order.factory = INVALID_ID,
    }
}

/// `AIPlayer::queueUnits`: for each order waiting, units in the area are
/// recruited first, then a factory is asked to make the next.
fn queue_units(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    queue_supply_truck(list, ctx, player)?;
    let center = base_center(ctx, player);
    let max_recruit = ctx.ai_data.max_recruit_distance;
    let mut at = 0;
    while at < ai_of(ctx, player).team_build_queue.len() {
        let queued = ai_of(ctx, player).team_build_queue[at].clone();
        let team = queued.team;
        let template = &ctx.teams.prototypes[proto_of(ctx, team)].template;
        let mut home = template.home_location;
        let mut has_home = template.has_home_location;
        if !has_home {
            if let Some(center) = center {
                home = [center[0], center[1], 0.0];
                has_home = true;
            }
        }
        for slot in 0..queued.work_orders.len() {
            let mut order = queued.work_orders[slot];
            while order.is_waiting_to_build() {
                let Some(unit) = try_to_recruit(list, ctx, team, order.thing, home, max_recruit)
                else {
                    break;
                };
                order.num_completed += 1;
                set_team(list, ctx, unit, team)?;
                if has_home {
                    if let Some(module) = ai_module(list, unit) {
                        ai_move_to_position(list, ctx, unit, module, home, CommandSource::Ai)?;
                    }
                } else if ai_module(list, unit).is_some() {
                    crate::ai_player::ai_idle(list, ctx, unit)?;
                }
            }
            if order.is_waiting_to_build() {
                start_training(list, ctx, player, &mut order, queued.priority_build);
            } else {
                validate_factory(list, ctx, player, &mut order);
            }
            ai_of(ctx, player).team_build_queue[at].work_orders[slot] = order;
        }
        at += 1;
    }
    Ok(())
}

/// `AIPlayer::checkForSupplyCenter`: a building with a
/// `SupplyCenterDockUpdate` wants the gatherers its side's `AIData` gives
/// for the difficulty (normal, as the global difficulty is not ported),
/// and one more that comes with it, from none yet (-1).
fn check_for_supply_center(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    index: usize,
    center: usize,
) {
    let has_center = (0..list.objects[center].modules.len()).any(|module| {
        matches!(
            module_data(list, ctx, center, module),
            Some(ModuleData::SupplyCenterDockUpdate(_))
        )
    });
    if !has_center {
        return;
    }
    let side = &ctx.players.players[player].side;
    let desired = ctx.ai_data.side_info(side).map_or(0, |info| info.normal);
    let info = &mut ctx.players.players[player].build_list[index];
    info.is_supply_building = true;
    info.current_gatherers = -1;
    info.desired_gatherers = desired + 1;
}

/// `AIPlayer::queueSupplyTruck`: while a supply center on the build list wants
/// more gatherers, a lost one is sent to it, or a truck is queued at the front,
/// the first one for a center free and on its factory already. A center that
/// has enough is recounted: a rebuild hole is skipped, a nearby supply source
/// of another player must have cash and not be an enemy, and the harvesters
/// whose preferred dock is the center are counted, the idle ones told to dock
/// again with a player's command, and the count kept.
fn queue_supply_truck(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    let queued = ai_of(ctx, player)
        .team_build_queue
        .iter()
        .any(|team| team.work_orders.iter().any(|o| o.is_resource_gatherer));
    if queued {
        return Ok(());
    }
    let mut harvesters = Vec::new();
    for &proto in &ctx.players.players[player].team_prototypes {
        for &team in &ctx.teams.prototypes[proto].instances {
            for &member in &ctx.teams.teams[team].members {
                let thing = &ctx.things.templates[list.objects[member].template];
                if !is_kind_of(thing, "HARVESTER") {
                    continue;
                }
                if let Some(module) = ai_module(list, member) {
                    let ModuleState::Ai(state) = &list.objects[member].modules[module].state else {
                        unreachable!("an AI module");
                    };
                    if state.supply_truck.is_some() {
                        harvesters.push((member, module));
                    }
                }
            }
        }
    }
    for index in 0..ctx.players.players[player].build_list.len() {
        let info = &ctx.players.players[player].build_list[index];
        if !info.is_supply_building {
            continue;
        }
        let (desired, current, center_id) = (
            info.desired_gatherers,
            info.current_gatherers,
            info.object_id,
        );
        if current >= desired {
            // A full center is recounted rather than queued for: a lost
            // truck, or one that never docked, is found and sent back.
            let Some(center) = list.find(center_id) else {
                continue;
            };
            if is_kind_of(
                &ctx.things.templates[list.objects[center].template],
                "REBUILD_HOLE",
            ) {
                continue;
            }
            let position = list.objects[center].position;
            let radius =
                SUPPLY_CENTER_CLOSE_DIST + bounding_circle_radius(&list.objects[center].geometry);
            let source =
                crate::partition::closest_object_to_position_2d(list, position, radius, |other| {
                    let o = &list.objects[other];
                    if o.off_map {
                        return Ok(false);
                    }
                    if !is_kind_of(&ctx.things.templates[o.template], "SUPPLY_SOURCE") {
                        return Ok(false);
                    }
                    Ok(controlling_player(list, ctx, other) != player)
                })?;
            let Some(source) = source else {
                continue;
            };
            // A source with no warehouse module is taken as it is; one with
            // the module must still have cash and not be the player's enemy.
            let boxes = list.objects[source]
                .modules
                .iter()
                .find_map(|m| match &m.state {
                    ModuleState::Dock(dock) if dock.is_warehouse => Some(dock.boxes_stored),
                    _ => None,
                });
            if let Some(boxes) = boxes {
                if boxes * ctx.base_value_per_supply_box <= 0 {
                    continue;
                }
                let owner = controlling_player(list, ctx, source);
                let relationship = ctx.players.players[player]
                    .team_relations
                    .get(&list.objects[source].team)
                    .copied()
                    .or_else(|| ctx.players.players[player].relations.get(&owner).copied())
                    .unwrap_or(Relationship::Neutral);
                if relationship == Relationship::Enemies {
                    continue;
                }
            }
            check_for_supply_center(list, ctx, player, index, center);
            let center_id = list.objects[center].id;
            let mut cur_gatherers = 0;
            for &(member, module) in &harvesters {
                let ModuleState::Ai(state) = &list.objects[member].modules[module].state else {
                    unreachable!("an AI module");
                };
                if state.preferred_dock != center_id {
                    continue;
                }
                cur_gatherers += 1;
                if !crate::ai::supply::is_currently_ferrying_supplies(state.supply_truck) {
                    // Note - although this is the AI, the command is sent as
                    // CMD_FROM_PLAYER so the dock object sticks in the
                    // docking interface, as the original comments.
                    crate::ai::docking::ai_dock(
                        list,
                        ctx,
                        member,
                        module,
                        center,
                        CommandSource::Player,
                    )?;
                }
            }
            ctx.players.players[player].build_list[index].current_gatherers = cur_gatherers;
            continue;
        }
        for &(member, module) in &harvesters {
            let ModuleState::Ai(state) = &list.objects[member].modules[module].state else {
                unreachable!("an AI module");
            };
            if list.find(state.preferred_dock).is_some() {
                continue;
            }
            let ferrying = crate::ai::supply::is_currently_ferrying_supplies(state.supply_truck);
            if ferrying || state.force_wanting {
                if let Some(center) = list.find(center_id) {
                    ctx.players.players[player].build_list[index].current_gatherers += 1;
                    crate::ai::docking::ai_dock(
                        list,
                        ctx,
                        member,
                        module,
                        center,
                        CommandSource::Player,
                    )?;
                    return Ok(());
                }
            }
        }
        if harvesters.len() as i32 >= desired * 3 {
            continue;
        }
        let can_build_units = ctx.players.players[player].can_build_units;
        ctx.players.players[player].can_build_units = true;
        // `ThingFactory::firstTemplate` walks the original's list from the
        // head, where each newly loaded template was linked; the port keeps
        // templates in definition order, so its head is the last one.
        let truck = (0..ctx.things.templates.len()).rev().find_map(|thing| {
            if !is_kind_of(&ctx.things.templates[thing], "HARVESTER") {
                return None;
            }
            find_factory(list, ctx, player, thing, false).map(|factory| (thing, factory))
        });
        if let Some((thing, factory)) = truck {
            let mut order = WorkOrder {
                thing,
                factory: INVALID_ID,
                num_required: 1,
                required: true,
                is_resource_gatherer: true,
                ..WorkOrder::default()
            };
            if current == -1 {
                order.factory = list.objects[factory].id;
                ctx.players.players[player].build_list[index].current_gatherers = 0;
            } else {
                start_training(list, ctx, player, &mut order, true);
            }
            let team = ctx.players.players[player]
                .default_team
                .expect("a computer player's default team");
            let frame_started = ctx.frame;
            let ai = ai_of(ctx, player);
            ai.team_build_queue.insert(
                0,
                TeamInQueue {
                    work_orders: vec![order],
                    priority_build: true,
                    frame_started,
                    team,
                    ..TeamInQueue::default()
                },
            );
            ai.team_delay = 0;
        }
        ctx.players.players[player].can_build_units = can_build_units;
    }
    Ok(())
}

/// `Player::update`'s pass over one player's teams: `Team::updateGenericScripts`
/// for each of the player's prototypes and each of their instances, newest
/// first, and each hook from 0. A prototype's hooks are resolved together on
/// its first attempt; an empty name or one no script has stays off, as does a
/// one-shot hook once its conditions have succeeded.
pub(crate) fn update_generic_scripts(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    if list.scripts.is_none() {
        return Ok(());
    }
    for proto in ctx.players.players[player].team_prototypes.clone() {
        for team in ctx.teams.prototypes[proto].instances.clone() {
            for slot in 0..MAX_GENERIC_SCRIPTS {
                let attempted = list
                    .team_generic_script_attempted
                    .get(&team)
                    .copied()
                    .unwrap_or([true; MAX_GENERIC_SCRIPTS]);
                if !attempted[slot] {
                    continue;
                }
                let Some(script) = generic_script_for(list, ctx, proto, slot) else {
                    set_generic_script_attempted(list, team, slot, false);
                    continue;
                };
                let owner = ctx.teams.prototypes[proto].owner;
                // `evaluateConditions(script, team)` makes the team the
                // calling team. The player-condition entry point latches the
                // player instead, so the condition team carries the same team
                // for `<This Team>` while its conditions run.
                let saved_condition_team = engine(list).condition_team;
                engine(list).condition_team = Some(team);
                let success = evaluate_conditions_for_player(list, ctx, &script, owner);
                engine(list).condition_team = saved_condition_team;
                let success = success?;
                if crate::trace::wants_scripts(ctx.frame) {
                    eprintln!(
                        "T {} 0 generic team {team} {} slot {slot} {} -> {success}",
                        ctx.frame,
                        String::from_utf8_lossy(&ctx.teams.prototypes[proto].name),
                        String::from_utf8_lossy(&script.name)
                    );
                }
                if !success {
                    continue;
                }
                if script.is_one_shot {
                    set_generic_script_attempted(list, team, slot, false);
                }
                friend_execute_action(list, ctx, &script.actions, team)?;
            }
        }
    }
    Ok(())
}

/// `TeamPrototype::getGenericScript`: the first attempt on any of a
/// prototype's teams resolves every hook name at once and keeps the
/// results, empty and missing names included, so later attempts never look
/// the names up again.
fn generic_script_for(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    proto: usize,
    slot: usize,
) -> Option<Rc<Script>> {
    if let Some(scripts) = list.team_generic_scripts.get(&proto) {
        return scripts[slot].clone();
    }
    let mut scripts: [Option<Rc<Script>>; MAX_GENERIC_SCRIPTS] = std::array::from_fn(|_| None);
    for (slot, script) in scripts.iter_mut().enumerate() {
        let name = ctx.teams.prototypes[proto].template.team_generic_scripts[slot].clone();
        if !name.is_empty() {
            *script = find_script_by_name(list, &name);
        }
    }
    let scripts = list.team_generic_scripts.entry(proto).or_insert(scripts);
    scripts[slot].clone()
}

fn set_generic_script_attempted(list: &mut ObjectList, team: usize, slot: usize, value: bool) {
    list.team_generic_script_attempted
        .entry(team)
        .or_insert([true; MAX_GENERIC_SCRIPTS])[slot] = value;
}

/// `AIPlayer::doTeamBuilding`, or `AISkirmishPlayer`'s, which never waits more
/// than three seconds and checks every two instead of five.
pub(crate) fn do_team_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    if !ctx.players.players[player].can_build_units {
        return update_generic_scripts(list, ctx, player);
    }
    let skirmish = is_skirmish(ctx, player);
    let ai = ai_of(ctx, player);
    if !ai.ready_to_build_team {
        ai.team_timer -= 1;
        if ai.team_timer <= 0 {
            ai.ready_to_build_team = true;
            ai.team_delay = 0;
        }
        if skirmish && ai.team_timer > 3 * LOGICFRAMES_PER_SECOND {
            ai.team_timer = 3 * LOGICFRAMES_PER_SECOND;
        }
    }
    ai.team_delay -= 1;
    if ai.team_delay < 1 {
        queue_units(list, ctx, player)?;
        if ai_of(ctx, player).ready_to_build_team && select_team_to_build(list, ctx, player)? {
            queue_units(list, ctx, player)?;
        }
        let seconds = if skirmish { 2 } else { 5 };
        ai_of(ctx, player).team_delay = seconds * LOGICFRAMES_PER_SECOND;
    }
    update_generic_scripts(list, ctx, player)
}

impl TeamInQueue {
    /// `isBuildTimeExpired`.
    fn is_build_time_expired(&self, ctx: &NewObjectContext<'_>) -> bool {
        let idle = ctx.teams.prototypes[proto_of(ctx, self.team)]
            .template
            .initial_idle_frames;
        idle >= 1 && i64::from(ctx.frame) > i64::from(self.frame_started) + i64::from(idle)
    }

    /// `isMinimumBuilt`.
    fn is_minimum_built(&self) -> bool {
        self.work_orders.iter().all(|order| {
            let count = order.num_completed + i32::from(order.factory != INVALID_ID);
            order.num_required <= count || !order.required
        })
    }

    /// `areBuildsComplete`.
    fn are_builds_complete(&self) -> bool {
        self.work_orders
            .iter()
            .all(|order| order.factory == INVALID_ID)
    }

    /// `isAllBuilt`.
    fn is_all_built(&self) -> bool {
        self.work_orders
            .iter()
            .all(|order| order.num_required <= order.num_completed)
    }
}

fn any_idle(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize) -> bool {
    ctx.teams.teams[team].members.iter().any(|&member| {
        ai_module(list, member).is_some_and(|module| crate::ai::is_idle_now(list, member, module))
    })
}

/// `ScriptEngine::clearTeamFlags`.
fn clear_team_flags(list: &mut ObjectList) {
    const FLAGS: [&[u8]; 8] = [
        b"USA Team is Building",
        b"USA Air Team Is Building",
        b"USA Inf Team Is Building",
        b"China Team is Building",
        b"China Air Team Is Building",
        b"China Inf Team Is Building",
        b"GLA Team is Building",
        b"GLA Inf Team is Building",
    ];
    if list.scripts.is_none() {
        return;
    }
    for flag in &mut engine(list).flags {
        if FLAGS.contains(&flag.0.as_slice()) {
            flag.1 = false;
        }
    }
}

/// `AIPlayer::checkQueuedTeams`: a team out of time goes to the ready queue
/// with its minimum built and nothing still building, or is disbanded onto the
/// default team; one all built goes too; and one still building may run its
/// actions for its idle members.
pub(crate) fn check_queued_teams(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    let mut at = 0;
    while at < ai_of(ctx, player).team_build_queue.len() {
        let queued = ai_of(ctx, player).team_build_queue[at].clone();
        if !queued.is_build_time_expired(ctx) {
            at += 1;
            continue;
        }
        if queued.is_minimum_built() {
            if !queued.are_builds_complete() {
                at += 1;
                continue;
            }
            let ai = ai_of(ctx, player);
            let entry = ai.team_build_queue.remove(at);
            ai.team_ready_queue.insert(0, entry);
        } else {
            ai_of(ctx, player).team_build_queue.remove(at);
            disband(list, ctx, queued.team)?;
            if is_skirmish(ctx, player) {
                clear_team_flags(list);
            }
        }
        // `iter = iterate_TeamBuildQueue()` restarts the list, and the for
        // loop's `advance()` then passes over its new head.
        at = 1;
    }
    let mut at = 0;
    while at < ai_of(ctx, player).team_build_queue.len() {
        let queued = ai_of(ctx, player).team_build_queue[at].clone();
        if queued.is_all_built() {
            let ai = ai_of(ctx, player);
            let entry = ai.team_build_queue.remove(at);
            ai.team_ready_queue.insert(0, entry);
            // `iter = iterate_TeamBuildQueue()` restarts the list, and the for
            // loop's `advance()` then passes over its new head.
            at = 1;
            continue;
        }
        if any_idle(list, ctx, queued.team) {
            run_production_actions(list, ctx, queued.team)?;
        }
        at += 1;
    }
    Ok(())
}

/// `TeamInQueue::disband`.
fn disband(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> io::Result<()> {
    let proto = proto_of(ctx, team);
    let owner = ctx.teams.prototypes[proto].owner;
    let default_team = ctx.players.players[owner].default_team;
    let Some(new_team) = default_team.filter(|&default| default != team) else {
        // The entry keeps its team, which `TeamInQueue::~TeamInQueue`
        // activates when `checkQueuedTeams` deletes it (`AIPlayer.cpp:3533`).
        if default_team == Some(team) {
            ctx.teams.teams[team].set_active();
        }
        return Ok(());
    };
    while let Some(&member) = ctx.teams.teams[team].members.first() {
        set_team(list, ctx, member, new_team)?;
    }
    if !ctx.teams.prototypes[proto].is_singleton {
        delete_team_instance(list, ctx, team);
    }
    Ok(())
}

/// `AIPlayer::checkReadyTeams`: a ready team starts when all are idle, when any
/// is and it has actions to run, or a minute on regardless: it becomes active,
/// or a reinforcement joins its team.
pub(crate) fn check_ready_teams(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    let mut at = 0;
    while at < ai_of(ctx, player).team_ready_queue.len() {
        let queued = ai_of(ctx, player).team_ready_queue[at].clone();
        let team = queued.team;
        let time_expired = i64::from(queued.frame_started) + 60 * i64::from(LOGICFRAMES_PER_SECOND)
            < i64::from(ctx.frame);
        let (mut all_idle, some_idle);
        if queued.reinforcement {
            let unit = reinforcement(list, queued.reinforcement_id);
            all_idle =
                unit.is_none_or(|(object, module)| crate::ai::is_idle_now(list, object, module));
            some_idle = unit.is_some() && all_idle;
        } else {
            all_idle = ctx.teams.teams[team].members.iter().all(|&member| {
                list.objects[member].effectively_dead
                    || ai_module(list, member)
                        .is_none_or(|module| crate::ai::is_idle_now(list, member, module))
            });
            some_idle = any_idle(list, ctx, team);
        }
        let template = &ctx.teams.prototypes[proto_of(ctx, team)].template;
        if some_idle && template.execute_actions && list.scripts.is_some() {
            let name = template.production_condition.clone();
            if find_script_by_name(list, &name).is_some_and(|s| !s.actions.is_empty()) {
                all_idle = true;
            }
        }
        if !(all_idle || time_expired) {
            at += 1;
            continue;
        }
        ai_of(ctx, player).team_ready_queue.remove(at);
        if queued.reinforcement {
            if let Some((object, module)) = reinforcement(list, queued.reinforcement_id) {
                join_team(list, ctx, object, module)?;
            }
            // `deleteInstance(team)`: `TeamInQueue::~TeamInQueue` activates
            // the entry's team (`AIPlayer.cpp:3533-3534`), so a reinforcement
            // entry starts a team still waiting in the ready queue.
            ctx.teams.teams[team].set_active();
        } else {
            ctx.teams.teams[team].set_active();
            if is_skirmish(ctx, player) {
                clear_team_flags(list);
            }
        }
        // `iter = iterate_TeamReadyQueue()` restarts the list, and the for
        // loop's `advance()` then passes over its new head.
        at = 1;
    }
    Ok(())
}

fn reinforcement(list: &ObjectList, id: ObjectId) -> Option<(usize, usize)> {
    let object = list.find(id)?;
    ai_module(list, object).map(|module| (object, module))
}

/// `AIUpdateInterface::joinTeam`: the cleared machine wakes the AI; it goes
/// where the first other member able to
/// stands, if that one is idle. Otherwise it adopts the busy member's goal
/// object (or its goal position, when it has none) and command source, and
/// enters the state machine's default state.
fn join_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    if crate::ai::ai(list, object, module).is_ai_dead
        || is_kind_of(thing, "IMMOBILE")
        || o.disabled_mask != 0
    {
        return Ok(());
    }
    choose_locomotor_set(list, ctx, object, module, LOCOMOTORSET_NORMAL);
    exit_state_to_clear(list, ctx, object, module)?;
    // `AIStateMachine::clear`: `StateMachine::clear` leaves no current state
    // and `internalClear` forgets the goal object and position; the goal path
    // is cleared too.
    {
        let machine = crate::ai::ai_mut(list, object, module)
            .machine
            .as_mut()
            .expect("a machine");
        machine.goal_object = INVALID_ID;
        machine.goal_position = [0.0; 3];
        machine.goal_path.clear();
    }
    // `AIStateMachine::clear` ends with `friend_notifyStateMachineChanged`,
    // whose `wakeUpNow` wakes an AI asleep past next frame (`call 0x5a8e90`
    // from `joinTeam`'s `clear`, 0x5ab6b5, in the retail build).
    crate::ai::moving::wake_up_now(list, ctx, object, module);
    let team = list.objects[object].team;
    let other = ctx.teams.teams[team]
        .members
        .iter()
        .copied()
        .find(|&member| {
            member != object
                && ai_module(list, member).is_some()
                && list.objects[member].disabled_mask & DISABLED_HELD == 0
        });
    let Some(other) = other else {
        // With no other member nothing sets a state after `clear()`, so the
        // machine is left with none (`ea-AIUpdate.cpp:2550-2591`).
        crate::ai::ai_mut(list, object, module)
            .machine
            .as_mut()
            .expect("a machine")
            .state = AiStateId::Stateless;
        return Ok(());
    };
    let their_module = ai_module(list, other).expect("an AI");
    if !crate::ai::is_idle_now(list, other, their_module) {
        // `if (ai->getGoalObject()) setGoalObject(...) else
        // setGoalPosition(ai->getGoalPosition())`. `getGoalObject` resolves
        // the ID now, so a goal that is gone leaves the position branch;
        // `setGoalObject` also takes the object's position with its ID.
        let their_goal_object = crate::ai::machine_goal_object(list, other, their_module);
        let their_goal_position = crate::ai::ai(list, other, their_module)
            .machine
            .as_ref()
            .expect("a machine")
            .goal_position;
        let goal_object_position = list
            .find(their_goal_object)
            .map(|goal| list.objects[goal].position);
        let state = crate::ai::ai_mut(list, object, module);
        let machine = state.machine.as_mut().expect("a machine");
        if let Some(goal_position) = goal_object_position {
            machine.goal_object = their_goal_object;
            machine.goal_position = goal_position;
        } else {
            machine.goal_position = their_goal_position;
        }
        state.last_command_source = CommandSource::Ai;
        // `StateID state = getCurrentStateID();` reads the joining machine
        // after `clear()`, so it is invalid; `setState(state)` therefore
        // enters the machine's default state, `AI_IDLE`, and `AIIdleState`
        // resets the mood check and draws its sleep offset.
        let now = ctx.frame;
        let force_idle_frames = ctx.force_idle_frames;
        let offset = ctx.random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY);
        let state = crate::ai::ai_mut(list, object, module);
        state.reset_next_mood_check_time(now, force_idle_frames);
        let machine = state.machine.as_mut().expect("a machine");
        machine.sleep_till = 0;
        machine.state = AiStateId::Idle;
        machine.idle_inited = true;
        machine.idle_initial_sleep_offset = offset as u16;
        return Ok(());
    }
    let position = list.objects[other].position;
    ai_move_to_position(list, ctx, object, module, position, CommandSource::Ai)
}

/// `AIPlayer::onUnitProduced`: from a factory (none at the start of the game
/// does nothing), the order waiting for this kind at that factory has one more:
/// the unit joins the order's team and heads for its home. A supply truck for
/// an order for one wants work and goes to a center wanting gatherers. A
/// reinforcement is remembered. A dozer that is not a supply truck starts base
/// building again, or, when the bridge queue is waiting for one
/// (`m_dozerQueuedForRepair`), becomes its reserved repair dozer and clears the
/// wait. `supplyTruck` is uninitialized in the original unless the unit has a
/// supply truck AI, and true in the retail build, so any other dozer does
/// neither.
pub fn on_unit_produced(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    factory: usize,
    unit: usize,
) -> io::Result<()> {
    if ctx.players.players[player].ai.is_none() {
        return Ok(());
    }
    let factory_id = list.objects[factory].id;
    let template = list.objects[unit].template;
    let mut supply_truck = true;
    let queue_len = ai_of(ctx, player).team_build_queue.len();
    'teams: for at in 0..queue_len {
        for slot in 0..ai_of(ctx, player).team_build_queue[at].work_orders.len() {
            let order = ai_of(ctx, player).team_build_queue[at].work_orders[slot];
            if order.factory != factory_id
                || order.num_completed >= order.num_required
                || !is_equivalent_to(ctx, template, order.thing)
            {
                continue;
            }
            let queued = &mut ai_of(ctx, player).team_build_queue[at];
            queued.work_orders[slot].num_completed += 1;
            queued.work_orders[slot].factory = INVALID_ID;
            let team = queued.team;
            if queued.reinforcement {
                queued.reinforcement_id = list.objects[unit].id;
            }
            set_team(list, ctx, unit, team)?;
            let module = ai_module(list, unit);
            let info = &ctx.teams.prototypes[proto_of(ctx, team)].template;
            if let (true, Some(module)) = (info.has_home_location, module) {
                let home = info.home_location;
                let goal = crate::ai::ai(list, unit, module)
                    .machine
                    .as_ref()
                    .map_or([0.0; 3], |m| m.goal_position);
                ai_follow_path(
                    list,
                    ctx,
                    unit,
                    module,
                    vec![goal, home],
                    INVALID_ID,
                    CommandSource::Ai,
                    true,
                )?;
            }
            if let Some(module) = module {
                let is_truck = crate::ai::ai(list, unit, module).supply_truck.is_some();
                if is_truck {
                    supply_truck = order.is_resource_gatherer;
                    if let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state {
                        state.force_wanting = supply_truck;
                    }
                    if supply_truck {
                        assign_gatherer(list, ctx, player, unit, module)?;
                    }
                }
            }
            break 'teams;
        }
    }
    let dozer = is_kind_of(&ctx.things.templates[template], "DOZER");
    let unit_id = list.objects[unit].id;
    let ai = ai_of(ctx, player);
    if !supply_truck && dozer {
        if ai.dozer_queued_for_repair {
            ai.repair_dozer = unit_id;
            ai.dozer_queued_for_repair = false;
        } else {
            ai.build_delay = 0;
            ai.structure_timer = 1;
        }
    }
    ai_of(ctx, player).team_delay = 0;
    Ok(())
}

/// The supply buildings wanting more gatherers each get one more on their
/// count, and this truck is sent to each of them in turn, as the player would.
fn assign_gatherer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    unit: usize,
    module: usize,
) -> io::Result<()> {
    for index in 0..ctx.players.players[player].build_list.len() {
        let info = &ctx.players.players[player].build_list[index];
        if !info.is_supply_building
            || info.desired_gatherers <= 0
            || info.desired_gatherers <= info.current_gatherers
        {
            continue;
        }
        if let Some(center) = list.find(info.object_id) {
            ctx.players.players[player].build_list[index].current_gatherers += 1;
            crate::ai::docking::ai_dock(list, ctx, unit, module, center, CommandSource::Player)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::BodyGlobals;
    use crate::minefield::MinefieldGlobals;
    use crate::player::PlayerList;
    use crate::script_engine::new_map;
    use crate::team::TeamFactory;
    use iron_dunes_core::random::Random;
    use iron_dunes_data::GameData;
    use iron_dunes_map::script::{Parameter, Script, ScriptAction, ScriptList};
    use iron_dunes_map::script_templates::{action, parameter};

    fn team_parameter(name: &[u8]) -> Parameter {
        Parameter {
            parameter_type: parameter::TEAM,
            initialized: true,
            int: 0,
            real: 0.0,
            string: name.to_vec(),
            coord: [0.0; 3],
            object_status: 0,
        }
    }

    #[test]
    fn create_time_production_action_runs_without_a_calling_team() {
        let mut data = GameData::default();
        data.init_upgrade_center();
        let mut name_keys = std::mem::take(&mut data.name_keys);
        let mut players = PlayerList::new(&mut name_keys);
        let mut teams = TeamFactory::default();
        let template = crate::team::TeamTemplateInfo {
            execute_actions: true,
            production_condition: b"CreateAction".to_vec(),
            ..Default::default()
        };
        let proto = teams.add_prototype(b"CreateTeam".to_vec(), 0, true, template, &mut name_keys);
        let script = Script {
            name: b"CreateAction".to_vec(),
            comment: Vec::new(),
            condition_comment: Vec::new(),
            action_comment: Vec::new(),
            is_active: true,
            is_one_shot: false,
            easy: true,
            normal: true,
            hard: true,
            is_subroutine: false,
            delay_evaluation_seconds: 0,
            or_conditions: Vec::new(),
            actions: vec![ScriptAction {
                action_type: action::TEAM_HUNT,
                parameters: vec![team_parameter(b"CreateTeam")],
            }],
            false_actions: Vec::new(),
        };
        let scripts = ScriptList {
            scripts: vec![script],
            groups: Vec::new(),
        };
        let mut random = Random::new(1);
        let mut list = ObjectList::default();
        list.scripts = Some(new_map(
            &teams,
            &mut name_keys,
            &mut random,
            &[Some(&scripts)],
        ));
        let mut ctx = NewObjectContext {
            things: &data.things,
            locomotors: &data.locomotors,
            players: &mut players,
            teams: &mut teams,
            name_keys: &mut name_keys,
            random: &mut random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 0,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &data.upgrades,
            commands: &data.commands,
            ai_data: data.active_ai_data(),
            weapons: &data.weapons,
            ocls: &data.ocls,
            fx_lists: &data.fx_lists,
            crates: &data.crates,
            ranks: &data.ranks,
            special_powers: &data.special_powers,
            sciences: &data.sciences,
            armors: &data.armor,
            player_templates: &data.player_templates,
            body: BodyGlobals::new(&data.global_data),
            minefield: MinefieldGlobals::new(&data.global_data),
            terrain: None,
            art: None,
        };

        let before = list.ai_groups.len();
        let team = create_inactive_team(&mut list, &mut ctx, b"CreateTeam")
            .unwrap()
            .expect("a team");
        assert_eq!(ctx.teams.teams[team].prototype, proto);
        assert!(!ctx.teams.teams[team].active);
        // The create-time run has no calling team, so the inactive singleton
        // cannot be found by name and creates no group.
        assert_eq!(list.ai_groups.len(), before);

        // `buildSpecificAITeam`'s second run passes the team, so the action
        // finds it and creates the group.
        run_production_actions(&mut list, &mut ctx, team).unwrap();
        assert_eq!(list.ai_groups.len(), before + 1);
    }
}
