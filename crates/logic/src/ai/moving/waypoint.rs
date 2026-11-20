// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `aiFollowWaypointPath` (alone, as a team, attacking) and
//! `AIFollowWaypointPathState` (AIUpdate.cpp, AIStates.cpp).

use super::*;

/// `aiFollowWaypointPath`, through `aiDoCommand` as [`ai_follow_path`]
/// is, then `privateFollowWaypointPath`: an immobile or disabled object
/// stays; an idle unit's machine is cleared, the waypoint (an index into
/// the terrain's) is its goal waypoint, the command's source kept, and it
/// enters `AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS`. A busy unit's state exits
/// first.
pub fn ai_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    source: CommandSource,
) -> io::Result<()> {
    let command = AiCommand::FollowWaypointPath(waypoint);
    if !check_can_follow(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    clear_for_command(list, ctx, object, module, source)?;
    enter_follow_waypoint_path(list, ctx, object, module, waypoint, false)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `aiFollowWaypointPathAsTeam`: the same with the state moving as a group.
pub fn ai_follow_waypoint_path_as_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    source: CommandSource,
) -> io::Result<()> {
    let command = AiCommand::FollowWaypointPathAsTeam(waypoint);
    if !check_can_follow(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    clear_for_command(list, ctx, object, module, source)?;
    enter_follow_waypoint_path(list, ctx, object, module, waypoint, true)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// What `aiFollowWaypointPath` and its like ask before `private...` clears
/// the machine: alive, awake if a computer's, not taken by a jet's own
/// handling, and mobile.
pub(in crate::ai) fn check_can_follow(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    source: CommandSource,
) -> io::Result<bool> {
    check_can_follow_limited(list, ctx, object, module, command, None, source)
}

/// [`check_can_follow`] for a command with a shot limit, which a locked
/// machine still puts on the current weapon.
pub(super) fn check_can_follow_limited(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    max_shots: Option<i32>,
    source: CommandSource,
) -> io::Result<bool> {
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(false);
    }
    reset_assault_transport_for_command(list, object, module, source);
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(false);
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(false);
    }
    if intercept_command(list, ctx, object, module, command, source)? {
        return Ok(false);
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    let name = thing.behavior_modules[i].name.as_slice();
    // An assault transport's machine is the plain AIStateMachine.
    if !MOVING_AI_MODULES.contains(&name) && name != b"AssaultTransportAIUpdate" {
        return Err(unsupported(&format!(
            "a unit with {} following a waypoint path is not ported",
            String::from_utf8_lossy(name)
        )));
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateFollowWaypointPath`'s clear and state are refused while
        // the machine is locked; the command source is still kept, and an
        // attack-follow's shot limit still set.
        ai_mut(list, object, module).last_command_source = source;
        if let Some(max_shots) = max_shots {
            crate::ai::chase::set_max_shot_count(list, object, max_shots);
        }
        return Ok(false);
    }
    Ok(!(kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0))
}

/// `AIStateMachine::clear` and the command's source.
pub(in crate::ai) fn clear_for_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<()> {
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    wake_up_now(list, ctx, object, module);
    ai_mut(list, object, module).last_command_source = source;
    Ok(())
}

pub(in crate::ai) fn waypoints<'a>(
    ctx: &NewObjectContext<'a>,
) -> &'a [oxide_hour_map::terrain_logic::Waypoint] {
    ctx.terrain.map_or(&[][..], |t| t.waypoints)
}

/// `AIFollowWaypointPathState::hasNextWaypoint` with EA's compiled
/// `ALLOW_BACKTRACK`: any link at all, even straight back to the prior
/// waypoint.
pub(super) fn has_next_waypoint(ctx: &NewObjectContext<'_>, current: usize) -> bool {
    !waypoints(ctx)[current].links.is_empty()
}

/// `AIFollowWaypointPathState::calcExtraPathDistance`: a tenth of a cell,
/// and the lengths across the ground of up to five first links ahead.
pub(in crate::ai) fn calc_extra_path_distance(ctx: &NewObjectContext<'_>, current: usize) -> f32 {
    let ways = waypoints(ctx);
    let mut extra = PATHFIND_CELL_SIZE_F / 10.0;
    let mut cur = current;
    for _ in 0..5 {
        let Some(&next) = ways[cur].links.first() else {
            return extra;
        };
        let (a, b) = (ways[cur].location, ways[next].location);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        extra += f64::from(dx * dx + dy * dy).sqrt() as f32;
        cur = next;
    }
    extra
}

/// `AIFollowWaypointPathState::computeGoal`: the waypoint's position, moved
/// by the unit's offset, on the ground (on a wall, which a unit's walk up is
/// not ported for, an error), the extra path distance, and whether the state
/// adjusts its destination: only at the path's last waypoint, where a
/// projectile's locomotor becomes precise in height. An offset goal off the
/// map is pulled back on; a waypoint itself off the map does not adjust, may
/// be walked to where the unit could not stand, and is appended to the
/// unit's path.
#[allow(clippy::too_many_arguments)]
pub(in crate::ai) fn compute_waypoint_goal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    offset: [f32; 2],
) -> io::Result<([f32; 3], bool, bool)> {
    let mut dest = waypoints(ctx)[current].location;
    // Waypoints are on the ground, except when they're on the wall.
    let on_wall = list.pathfinder.is_point_on_wall(dest[0], dest[1]);
    if on_wall {
        dest[2] = list.pathfinder.wall_height;
    }
    ai_mut(list, object, module).path_extra_distance = calc_extra_path_distance(ctx, current);
    let mut adjusts = !has_next_waypoint(ctx, current);
    let thing = &ctx.things.templates[list.objects[object].template];
    if adjusts && kind_of!(thing, "PROJECTILE") {
        set_precise_z_pos(list, object, module);
    }
    let mut goal = [dest[0] + offset[0], dest[1] + offset[1], dest[2]];
    if !on_wall {
        goal[2] = ground_height(ctx.terrain, goal[0], goal[1]);
    } else if !list.pathfinder.is_point_on_wall(goal[0], goal[1]) {
        goal = dest;
    }
    let hi = maximum_pathfind_extent(ctx);
    let inside = |p: [f32; 3]| 0.0 < p[0] && p[0] < hi[0] && 0.0 < p[1] && p[1] < hi[1];
    if inside(dest) && !inside(goal) {
        goal[0] = goal[0].max(PATHFIND_CELL_SIZE_F);
        goal[1] = goal[1].max(PATHFIND_CELL_SIZE_F);
        goal[0] = goal[0].min(hi[0] - PATHFIND_CELL_SIZE_F);
        goal[1] = goal[1].min(hi[1] - PATHFIND_CELL_SIZE_F);
    }
    let mut append = false;
    if !inside(goal) {
        adjusts = false;
        append = true;
        let state = ai_mut(list, object, module);
        if let Some(locomotor) = state.current_locomotor {
            state.locomotor_set.locomotors[locomotor].flags |= ALLOW_INVALID_POSITION;
        }
    }
    Ok((goal, adjusts, append))
}

/// `m_goalLayer`, as `computeGoal` sets it.
pub(super) fn waypoint_goal_layer(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    waypoint: usize,
) -> u8 {
    let dest = waypoints(ctx)[waypoint].location;
    if list.pathfinder.is_point_on_wall(dest[0], dest[1]) {
        LAYER_WALL
    } else {
        LAYER_GROUND
    }
}

/// `StateMachine::internalSetState` with
/// `AIFollowWaypointPathState::onEnter`: the machine's goal is the
/// waypoint, the goal computed ([`compute_waypoint_goal`]), then
/// [`internal_on_enter`]; it goes as fast as possible with the extra
/// distance again. With a next waypoint it does not adjust its
/// destination; at the last, a unit moving on the ground does, to the
/// nearest place it can reach (failing, which is not ported, otherwise),
/// and claims it.
pub(super) fn enter_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    as_group: bool,
) -> io::Result<()> {
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.goal_position = waypoints(ctx)[waypoint].location;
    let mut speed = FAST_AS_POSSIBLE;
    let mut group_offset = [0.0; 2];
    if as_group {
        let team = list.objects[object].team;
        ctx.teams.teams[team].current_waypoint = Some(waypoint);
        // `AIFollowWaypointPathState::onEnter` reads `ai->getGroup()`
        // (`reference/.../AIStates.cpp:4052-4066`); a unit not in a group
        // keeps FAST_AS_POSSIBLE and no offset. Direct callers that did not
        // create a group keep the old team-wide fallback.
        let members = match list.ai_group_of_object(object) {
            Some(group) => {
                speed = list.recompute_ai_group_speed(ctx, group).unwrap_or(speed);
                list.ai_group_members(group)
            }
            None => crate::ai::group::team_group(list, ctx, team),
        };
        let center = crate::ai::group::group_center(list, &members);
        let position = list.objects[object].position;
        group_offset = [position[0] - center[0], position[1] - center[1]];
    }
    let (goal, adjusts, append_goal_position) =
        compute_waypoint_goal(list, ctx, object, module, waypoint, group_offset)?;
    if move_on_enter_fails(list, object) {
        // `AIFollowWaypointPathState`'s failure state is `AI_IDLE`.
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    let mut move_to = new_move_to(list, object, module, goal, adjusts);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    let state = ai_mut(list, object, module);
    state.desired_speed = speed;
    state.path_extra_distance = calc_extra_path_distance(ctx, waypoint);
    if has_next_waypoint(ctx, waypoint) {
        move_to.adjusts_destination = false;
    } else {
        move_to.adjusts_destination =
            is_doing_ground_movement(list, ctx, object, ai(list, object, module))?;
        if get_adjusts_destination(list, object, module, move_to.adjusts_destination) {
            if !adjust_destination(list, ctx, object, &mut move_to.goal_position)? {
                // Breaking out of the path: it goes idle.
                let state = ai_mut(list, object, module);
                ending_move(state);
                enter_idle(list, ctx, object, module);
                return Ok(());
            }
            let layer = waypoint_goal_layer(list, ctx, waypoint);
            update_goal(list, ctx, object, move_to.goal_position, layer)?;
        }
    }
    machine(list, object, module).state = AiStateId::FollowWaypointPath(FollowWaypointPathState {
        move_to,
        current_waypoint: Some(waypoint),
        prior_waypoint: None,
        frames_sleeping: 0,
        as_group,
        group_offset,
        append_goal_position,
        attack_follow: false,
        attack: None,
    });
    Ok(())
}

/// `aiAttackFollowWaypointPath` and `aiAttackFollowWaypointPathAsTeam`:
/// as [`ai_follow_waypoint_path`], to the state that attacks along the way.
/// `privateAttackFollowWaypointPath` then puts the command's shot limit on
/// the current weapon (`ea-AIUpdate.cpp:3608-3628`), even when a locked
/// machine refused the clear and the state.
#[allow(clippy::too_many_arguments)]
pub fn ai_attack_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    as_team: bool,
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    let command = AiCommand::AttackFollowWaypointPath {
        waypoint,
        as_team,
        max_shots,
    };
    if !check_can_follow_limited(list, ctx, object, module, command, Some(max_shots), source)? {
        return Ok(());
    }
    clear_for_command(list, ctx, object, module, source)?;
    // `AIAttackFollowWaypointPathState::onEnter` clears its sub-machine and
    // sets it to `AI_IDLE` before the base state's `onEnter`
    // (`reference/community-AIStates.cpp:4451-4457`), so the sub-machine's
    // idle resets the mood check and draws first.
    let which = if as_team {
        crate::ai::AttackIdleMachine::FollowTeam
    } else {
        crate::ai::AttackIdleMachine::FollowIndividuals
    };
    crate::ai::enter_attack_idle(list, ctx, object, module, which);
    enter_follow_waypoint_path(list, ctx, object, module, waypoint, as_team)?;
    if let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state {
        state.attack_follow = true;
    } else {
        // The base `onEnter` failed (an immobile unit, or a last waypoint
        // no destination can be adjusted to): the machine's failure
        // transition is `AI_IDLE`, and the attack state's `onExit` sets
        // its sub-machine to `AI_IDLE` again before the main idle's
        // `onEnter` (`:4524-4528`), which re-enters and draws once more.
        crate::ai::leave_attack_idle(list, ctx, object, module, which);
    }
    wake_up_now(list, ctx, object, module);
    crate::ai::chase::set_max_shot_count(list, object, max_shots);
    Ok(())
}

/// `AIAttackFollowWaypointPathState::update` up to its base's: an attack
/// going on carries on, no longer moving; then a target found starts an
/// attack from the next frame; and once an attack ends the goal and path
/// are worked out anew. Whether the base's update goes on.
pub(super) fn update_attack_follow(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let mut retarget = false;
    let AiStateId::FollowWaypointPath(state) = &machine(list, object, module).state else {
        unreachable!("a follow waypoint path state");
    };
    if state.attack.is_some() {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::None;
        list.objects[object].module_conditions &= !crate::art::condition_bit("MOVING");
        if !crate::ai::attack::update_attack_of_attack_move(list, ctx, object, module)? {
            return Ok(false);
        }
        retarget = true;
    }
    crate::ai::check_for_crate_to_pickup(list, object, module);
    if let Some(target) =
        crate::ai::mood::next_mood_target(list, ctx, object, module, !retarget, false)?
    {
        crate::ai::attack::enter_attack_of_attack_move(list, ctx, object, module, target)?;
        return Ok(false);
    }
    if retarget {
        let AiStateId::FollowWaypointPath(state) = &machine(list, object, module).state else {
            unreachable!("a follow waypoint path state");
        };
        let current = state.current_waypoint.expect("a waypoint");
        let offset = state.group_offset;
        let (goal, adjusts, append) =
            compute_waypoint_goal(list, ctx, object, module, current, offset)?;
        let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
            unreachable!("a follow waypoint path state");
        };
        state.move_to.goal_position = goal;
        state.move_to.adjusts_destination = adjusts;
        state.move_to.waiting_for_path = true;
        state.append_goal_position = append;
        let adjusts = get_adjusts_destination(list, object, module, adjusts);
        request_path(list, ctx, object, module, goal, adjusts)?;
        starting_move(ai_mut(list, object, module));
    }
    Ok(true)
}

/// `AIFollowWaypointPathState::update`: asleep, it counts down. The
/// machine's goal is its waypoint; a computer's alert unit turns to the
/// attacking state (its sub-machine's idle entered at once), and its old
/// state's update goes on: the move runs once more and, if it ends there,
/// the old state still draws its next waypoint, moves the team on and asks
/// for that path, though what it returns does not count. Whether the
/// attacking state's idle was entered so. Then the move updates ([`update_move_to`]'s
/// internal part). A move that ends goes on to a random next waypoint,
/// its goal computed as on entering, the last one to be adjusted to a
/// place it can reach; with no next waypoint or none reachable, the unit
/// goes idle. The waypoint it completed, and those noted for it, are the
/// scripts'.
pub(crate) fn update_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
        unreachable!("a follow waypoint path state");
    };
    if state.attack_follow && !update_attack_follow(list, ctx, object, module)? {
        return Ok(false);
    }
    let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
        // An attack's end can end the path: it is over.
        return Ok(false);
    };
    if state.frames_sleeping > 0 {
        state.frames_sleeping -= 1;
        return Ok(false);
    }
    let current = state.current_waypoint.expect("a waypoint");
    let (as_group, group_offset, append) = (
        state.as_group,
        state.group_offset,
        state.append_goal_position,
    );
    let goal = state.move_to.goal_position;
    machine(list, object, module).goal_position = waypoints(ctx)[current].location;
    let attack_follow = matches!(
        &machine(list, object, module).state,
        AiStateId::FollowWaypointPath(state) if state.attack_follow
    );
    if !attack_follow && move_becomes_attack_move(list, ctx, object, module) {
        let old = machine(list, object, module).state.clone();
        ai_attack_follow_waypoint_path(
            list,
            ctx,
            object,
            module,
            current,
            as_group,
            crate::weapon::NO_MAX_SHOTS_LIMIT,
            CommandSource::Ai,
        )?;
        let moved_on = !matches!(
            &machine(list, object, module).state,
            AiStateId::FollowWaypointPath(state) if !state.attack_follow
        );
        if moved_on {
            // `AIAttackFollowWaypointPathState::onEnter` entered its
            // sub-machine's idle inside the command
            // ([`ai_attack_follow_waypoint_path`]), before the old update
            // goes on, so its draw comes first.
            let entered = std::mem::replace(&mut machine(list, object, module).state, old);
            // `AIFollowWaypointPathState::update` changes the machine's state
            // through `aiAttackFollowWaypointPathAsTeam` but keeps running the
            // old state's update; the state machine later ignores its return
            // code because the current state changed.  Part of that continued
            // work is the skirmish group check below, which creates a fresh
            // team group on this frame.
            let status = internal_move_status(list, ctx, object, module)?;
            let status = skirmish_group_check(list, ctx, object, as_group, goal, status);
            if status != MoveStatus::Continue {
                // The old update goes on to the next waypoint: its draw,
                // the team's waypoint and the unit's path are kept, though
                // the machine ignores what the old state returns.
                let next = crate::ai::wander::next_waypoint_allow_backtrack(
                    list, ctx, object, module, current,
                );
                let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state
                else {
                    unreachable!("a follow waypoint path state");
                };
                state.prior_waypoint = Some(current);
                state.current_waypoint = next;
                match next {
                    None => ai_mut(list, object, module).completed_waypoint = Some(current),
                    Some(next) => {
                        if as_group {
                            let team = list.objects[object].team;
                            ctx.teams.teams[team].current_waypoint = Some(next);
                        }
                        set_next_goal(list, ctx, object, module, next, group_offset, true)?;
                    }
                }
            }
            machine(list, object, module).state = entered;
            return Ok(true);
        }
    }
    if append {
        let state = ai_mut(list, object, module);
        if !state.waiting_for_path {
            if let Some(path) = &mut state.path {
                path.append_at_tail(goal, LAYER_GROUND);
                let AiStateId::FollowWaypointPath(follow) =
                    &mut machine(list, object, module).state
                else {
                    unreachable!("a follow waypoint path state");
                };
                follow.append_goal_position = false;
            }
        }
    }
    let team = list.objects[object].team;
    let mut current = current;
    if as_group && ctx.teams.teams[team].current_waypoint != Some(current) {
        // The team has gone on: so does this member.
        let prior = current;
        let Some(next) = ctx.teams.teams[team].current_waypoint else {
            let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state
            else {
                unreachable!("a follow waypoint path state");
            };
            state.prior_waypoint = Some(prior);
            state.current_waypoint = None;
            exit_follow_waypoint_path(list, ctx, object, module);
            return Ok(false);
        };
        let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
            unreachable!("a follow waypoint path state");
        };
        state.prior_waypoint = Some(prior);
        state.current_waypoint = Some(next);
        if !set_next_goal(list, ctx, object, module, next, group_offset, false)? {
            return Ok(false);
        }
        current = next;
    }
    let status = internal_move_status(list, ctx, object, module)?;
    // The group check measures from `m_goalPosition` as it is now: a
    // member following its team on has just computed the new waypoint's.
    let goal = match &machine(list, object, module).state {
        AiStateId::FollowWaypointPath(state) => state.move_to.goal_position,
        _ => goal,
    };
    let status = skirmish_group_check(list, ctx, object, as_group, goal, status);
    if status == MoveStatus::Continue {
        return Ok(false);
    }
    let next = crate::ai::wander::next_waypoint_allow_backtrack(list, ctx, object, module, current);
    let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
        unreachable!("a follow waypoint path state");
    };
    state.prior_waypoint = Some(current);
    state.current_waypoint = next;
    let Some(next) = next else {
        ai_mut(list, object, module).completed_waypoint = Some(current);
        exit_follow_waypoint_path(list, ctx, object, module);
        return Ok(false);
    };
    if as_group {
        ctx.teams.teams[team].current_waypoint = Some(next);
    }
    set_next_goal(list, ctx, object, module, next, group_offset, false)?;
    Ok(false)
}

/// `AIFollowWaypointPathState::update`'s temporary skirmish team `AIGroup`:
/// one fresh group per update, never destroyed.  `AIGroup::add` moves each
/// member out of its previous group, so that group empties and dies while
/// this one stays; `getCount`, the separately kept member size, bounds how
/// close the team's center must be to the state's goal to finish early
/// (`reference/.../AIStates.cpp:4166-4186`).
pub(super) fn skirmish_group_check(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    as_group: bool,
    goal: [f32; 3],
    mut status: MoveStatus,
) -> MoveStatus {
    if !as_group {
        return status;
    }
    let player = controlling_player(list, ctx, object);
    let skirmish = ctx.players.players[player]
        .ai
        .as_ref()
        .is_some_and(|ai| ai.kind == crate::player::AiKind::Skirmish);
    if skirmish {
        let team = list.objects[object].team;
        let group = list.create_team_ai_group(ctx, team);
        let members = list.ai_group_members(group);
        let center = crate::ai::group::group_center(list, &members);
        let count = list.ai_groups.group(group).map_or(0, |g| g.count());
        let (dx, dy) = (center[0] - goal[0], center[1] - goal[1]);
        let close = count as f32 * ctx.ai_data.skirmish_group_fudge_value;
        if f64::from(dx * dx + dy * dy).sqrt() as f32 <= close {
            status = MoveStatus::Arrived;
        }
    }
    status
}

/// `computeGoal(false)` for a next waypoint and what follows it in the state's
/// update: adjusting to the last, failing which the state ends, and asking for
/// a path. Whether the state goes on. A state already `replaced` by another
/// (its update running on after it switched the machine) does not end.
#[allow(clippy::too_many_arguments)]
pub(super) fn set_next_goal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    next: usize,
    offset: [f32; 2],
    replaced: bool,
) -> io::Result<bool> {
    let (mut goal, adjusts, append) =
        compute_waypoint_goal(list, ctx, object, module, next, offset)?;
    ai_mut(list, object, module).path_extra_distance = calc_extra_path_distance(ctx, next);
    let adjusting = get_adjusts_destination(list, object, module, adjusts);
    if adjusting
        && is_doing_ground_movement(list, ctx, object, ai(list, object, module))?
        && !adjust_destination(list, ctx, object, &mut goal)?
    {
        if !replaced {
            exit_follow_waypoint_path(list, ctx, object, module);
        }
        return Ok(false);
    }
    let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
        unreachable!("a follow waypoint path state");
    };
    state.move_to.goal_position = goal;
    state.move_to.adjusts_destination = adjusts;
    state.move_to.waiting_for_path = true;
    state.append_goal_position = append;
    starting_move(ai_mut(list, object, module));
    request_path(list, ctx, object, module, goal, adjusting)?;
    if adjusting {
        let layer = waypoint_goal_layer(list, ctx, next);
        update_goal(list, ctx, object, goal, layer)?;
    }
    Ok(true)
}

/// The machine going idle, with `AIFollowWaypointPathState::onExit`.
pub(in crate::ai) fn exit_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    end_follow_waypoint_path(list, object, module);
    enter_idle(list, ctx, object, module);
}

/// `AIFollowWaypointPathState::onExit`, wherever the machine goes next.
pub(in crate::ai) fn end_follow_waypoint_path(list: &mut ObjectList, object: usize, module: usize) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags &= !(PRECISE_Z_POS | ULTRA_ACCURATE);
    }
    ending_move(state);
}
