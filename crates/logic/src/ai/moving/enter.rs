// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `aiEnter` and `AIEnterState`, and a jet's landing on an airfield's
//! parking place (`JetAIUpdate::doLandingCommand`) (AIUpdate.cpp,
//! AIStates.cpp, JetAIUpdate.cpp).

use super::*;

/// `aiEnter`, through `aiDoCommand`: `isAllowedToRespondToAiCommands`
/// rejects the dead, a computer player's sleeping units and a player's
/// command to a module that forbids them before the railed transport's
/// player filter and any dispatch.
pub fn ai_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    // `AssaultTransportAIUpdate::aiDoCommand` forgets its members for a
    // command from outside the AI before the base dispatch.
    reset_assault_transport_for_command(list, object, module, source);
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands)
    {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let id = list.objects[goal].id;
    if intercept_command(list, ctx, object, module, AiCommand::Enter(id), source)? {
        return Ok(());
    }
    private_enter(list, ctx, object, module, goal, source)
}

/// `privateEnter` and `AIEnterState::onEnter`.
pub(super) fn private_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    if !MOVING_AI_MODULES.contains(&thing.behavior_modules[i].name.as_slice())
        && thing.behavior_modules[i].name.as_slice() != b"AssaultTransportAIUpdate"
    {
        return Err(unsupported(&format!(
            "a unit with {} entering is not ported",
            String::from_utf8_lossy(&thing.behavior_modules[i].name)
        )));
    }
    if kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateEnter`'s clear, goal and state are refused while the
        // machine is locked; the command's source is still kept.
        ai_mut(list, object, module).last_command_source = source;
        return Ok(());
    }
    if !can_enter_object(list, ctx, object, goal, source, false)? {
        return Ok(());
    }
    // `JetAIUpdate::privateEnter` is its own: it lands at a parking place
    // rather than entering a contain.
    if ai(list, object, module).jet.is_some() {
        return private_enter_jet(list, ctx, object, module, goal, source);
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    wake_up_now(list, ctx, object, module);
    let (goal_id, position) = (list.objects[goal].id, list.objects[goal].position);
    ai_mut(list, object, module).last_command_source = source;
    // setGoalObject: the machine's goal position follows it. The goal
    // object stays the machine's after `AI_ENTER` fails (a full transport)
    // or ends, until something clears it, so a temporary `AI_MOVE_TO` kept
    // through the clear heads for it (`AIMoveToState::update`,
    // `reference/ea-AIStates.cpp:2091-2096`).
    let m = machine(list, object, module);
    m.goal_object = goal_id;
    m.goal_position = position;
    m.sleep_till = 0;
    if !can_enter_object(list, ctx, object, goal, source, true)? {
        // `AIEnterState::onEnter` fails; its failure state is `AI_IDLE`,
        // and the failed state's `onExit` still runs (`AIEnterState::onExit`
        // -> `AIInternalMoveToState::onExit`, then the enter flags).
        exit_enter(list, ctx, object, module);
        return Ok(());
    }
    let state = ai_mut(list, object, module);
    state.ignore_obstacle = goal_id;
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags |= ALLOW_INVALID_POSITION;
    }
    if move_on_enter_fails(list, object) {
        // `AIEnterState`'s failure state is `AI_IDLE`. The original's
        // `AIEnterState::onExit` still runs for the failed `onEnter` and
        // ends the move and clears the ignored goal and invalid position.
        exit_enter(list, ctx, object, module);
        return Ok(());
    }
    let mut move_to = new_move_to(list, object, module, position, false);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    machine(list, object, module).state = AiStateId::Enter(EnterState {
        move_to,
        goal: goal_id,
    });
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// A parking place interface on an object: a flight deck or an airfield,
/// and the module.
#[derive(Clone, Copy)]
pub(super) struct ParkingPlaceInterface {
    flight_deck: bool,
    object: usize,
    module: usize,
}

/// The first parking place interface in module order, as `getPP` finds it.
pub(super) fn first_parking_place(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<ParkingPlaceInterface> {
    (0..list.objects[object].modules.len()).find_map(|module| {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::FlightDeckBehavior(_)) => Some(ParkingPlaceInterface {
                flight_deck: true,
                object,
                module,
            }),
            Some(ModuleData::ParkingPlaceBehavior(_)) => Some(ParkingPlaceInterface {
                flight_deck: false,
                object,
                module,
            }),
            _ => None,
        }
    })
}

pub(super) fn reserve_parking_place(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    pp: ParkingPlaceInterface,
    id: ObjectId,
    offset: f32,
) -> io::Result<Option<crate::parking_place::PpInfo>> {
    if pp.flight_deck {
        crate::flight_deck::reserve_space(list, ctx, pp.object, pp.module, id, offset)
    } else {
        crate::parking_place::reserve_space(list, ctx, pp.object, pp.module, id, offset)
    }
}

pub(super) fn release_parking_place(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    pp: ParkingPlaceInterface,
    id: ObjectId,
) -> io::Result<()> {
    if pp.flight_deck {
        crate::flight_deck::release_space(list, pp.object, pp.module, id);
        Ok(())
    } else {
        crate::parking_place::release_space(list, ctx, pp.object, pp.module, id)
    }
}

/// `JetAIUpdate::doLandingCommand`, through `JetAIUpdate::privateEnter`:
/// reserve a parking place on the target, make it the jet's producer
/// (giving up an older one) and head back for landing. A target with no
/// parking place, such as a heal pad, leaves the jet be. A landing
/// already under way ignores the order.
pub(in crate::ai) fn private_enter_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    if ai(list, object, module)
        .jet
        .as_ref()
        .is_some_and(|jet| jet.landing_in_progress)
    {
        return Ok(());
    }
    let id = list.objects[object].id;
    let helipad = kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "PRODUCED_AT_HELIPAD"
    );
    if helipad {
        // The airfield's own position, unless a spot is found around it.
        let center = list.objects[goal].position;
        let radius = crate::minefield::bounding_circle_radius(&list.objects[goal].geometry) * 10.0;
        let found = crate::build_assistant::find_position_around(
            list,
            ctx,
            center,
            radius,
            crate::build_assistant::ANY_Z_DELTA,
            None,
        )?;
        if let Some(jet) = ai_mut(list, object, module).jet.as_mut() {
            jet.landing_pos_for_helipad = found.unwrap_or(center);
        }
    }
    let offset = crate::ai::jet::parking_offset(list, ctx, object);
    let mut chosen = None;
    for pp_module in 0..list.objects[goal].modules.len() {
        let pp = match module_data(list, ctx, goal, pp_module) {
            Some(ModuleData::FlightDeckBehavior(_)) => ParkingPlaceInterface {
                flight_deck: true,
                object: goal,
                module: pp_module,
            },
            Some(ModuleData::ParkingPlaceBehavior(_)) => ParkingPlaceInterface {
                flight_deck: false,
                object: goal,
                module: pp_module,
            },
            _ => continue,
        };
        // A helipad unit needs no space reserved; another jet reserves one
        // to find out whether the airfield will take it.
        if helipad || reserve_parking_place(list, ctx, pp, id, offset)?.is_some() {
            chosen = Some(pp);
            break;
        }
    }
    let Some(pp) = chosen else {
        return Ok(());
    };
    // If the jet was parked at another airfield, give that space up. A
    // dead, sold or non-airfield producer has no parking place to ask.
    let old = list.objects[object].producer;
    if old != INVALID_ID && old != list.objects[goal].id {
        if let Some(old) = list.find(old) {
            let old_o = &list.objects[old];
            if !old_o.effectively_dead
                && kind_of!(&ctx.things.templates[old_o.template], "FS_AIRFIELD")
                && old_o.status & status_bit!("SOLD") == 0
            {
                if let Some(old_pp) = first_parking_place(list, ctx, old) {
                    release_parking_place(list, ctx, old_pp, id)?;
                }
            }
        }
    }
    list.objects[object].producer = list.objects[goal].id;
    ai_mut(list, object, module)
        .jet
        .as_mut()
        .expect("a jet's state")
        .use_special_return_loco = false;
    ai_mut(list, object, module)
        .jet
        .as_mut()
        .expect("a jet's state")
        .allow_interrupt_for_reload = false;
    ai_mut(list, object, module).last_command_source = source;
    // `StateMachine::setState(RETURNING_FOR_LANDING)` and its onEnter.
    exit_state_to_clear(list, ctx, object, module)?;
    machine(list, object, module).sleep_till = 0;
    let initial = new_move_to(list, object, module, [0.0; 3], false);
    machine(list, object, module).state = AiStateId::ReturningForLanding(initial);
    let goal_position = if helipad {
        ai(list, object, module)
            .jet
            .as_ref()
            .expect("a jet's state")
            .landing_pos_for_helipad
    } else {
        let info =
            reserve_parking_place(list, ctx, pp, id, offset)?.expect("the space just reserved");
        let needs_runway = match module_data(list, ctx, object, module) {
            Some(ModuleData::JetAiUpdate(data)) => data.needs_runway,
            _ => unreachable!("a jet's data"),
        };
        if needs_runway {
            info.runway_approach
        } else {
            info.parking_space
        }
    };
    let mut state = new_move_to(list, object, module, goal_position, false);
    internal_on_enter(list, ctx, object, module, &mut state)?;
    machine(list, object, module).state = AiStateId::ReturningForLanding(state);
    Ok(())
}

/// `AIEnterState::onEnter` within another state: the move, if it may enter.
pub(in crate::ai) fn begin_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
) -> io::Result<Option<MoveToState>> {
    let (goal_id, position) = (list.objects[goal].id, list.objects[goal].position);
    machine(list, object, module).goal_position = position;
    let source = ai(list, object, module).last_command_source;
    if !can_enter_object(list, ctx, object, goal, source, true)? {
        return Ok(None);
    }
    let state = ai_mut(list, object, module);
    state.ignore_obstacle = goal_id;
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags |= ALLOW_INVALID_POSITION;
    }
    let mut move_to = new_move_to(list, object, module, position, false);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    Ok(Some(move_to))
}

/// `ActionManager::canEnterObject`, from the AI or a script. The guard
/// path has the same checks plus the aircraft/airfield special case, so
/// an aircraft looks for a place at an airfield there.
pub(super) fn can_enter_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
    source: CommandSource,
    check_capacity: bool,
) -> io::Result<bool> {
    crate::ai::guard::can_enter_object(list, ctx, object, target, source, check_capacity)
}

/// `AIEnterState::update`: without its goal, or when it may no longer
/// enter, it fails, attacking instead an enemy that took the goal if it can;
/// a goal carried in the air leaves it too. Held, it has entered. It heads
/// for the goal, and arriving (a goal in the air is waited for) a unit
/// close enough is put inside, as the border makes no collisions. Either way
/// the state goes idle ([`exit_enter`]).
pub(crate) fn update_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::Enter(state) = &machine(list, object, module).state else {
        unreachable!("an enter state");
    };
    let goal_id = state.goal;
    match update_enter_move(list, ctx, object, module, goal_id)? {
        EnterStatus::Going => Ok(()),
        EnterStatus::Ended => {
            // `StateMachine::updateStateMachine` ignores the status the
            // state returned if the state changed during its update: an
            // Internet Center's `onContaining` started the hacker hacking
            // and its `UNPACKING` must stand.
            let still_entering = matches!(
                machine(list, object, module).state,
                AiStateId::Enter(EnterState { goal, .. }) if goal == goal_id
            );
            if still_entering {
                exit_enter(list, ctx, object, module);
            }
            Ok(())
        }
        EnterStatus::AttackGoal(goal, source) => {
            crate::ai::attack::attack_object_from(list, ctx, object, module, goal, source)
        }
    }
}

/// What [`update_enter_move`] leaves to its state.
pub(in crate::ai) enum EnterStatus {
    Going,
    Ended,
    /// An enemy took the goal, and it can be attacked.
    AttackGoal(usize, CommandSource),
}

/// `AIEnterState::update`, without ending its state.
pub(in crate::ai) fn update_enter_move(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal_id: crate::object::ObjectId,
) -> io::Result<EnterStatus> {
    let Some(goal) = list.find(goal_id) else {
        return Ok(EnterStatus::Ended);
    };
    let above = |list: &ObjectList, at: usize| -> io::Result<bool> {
        let [x, y, z] = list.objects[at].position;
        Ok(z - crate::ai::clipped_layer_height(
            &list.bridges,
            &list.pathfinder,
            ctx,
            x,
            y,
            list.objects[at].layer,
        )? > 0.0)
    };
    let goal_above = above(list, goal)?;
    let self_above = above(list, object)?;
    if list.objects[goal].contained_by.is_some() && goal_above && !self_above {
        return Ok(EnterStatus::Ended);
    }
    let position = list.objects[goal].position;
    internal(list, object, module).goal_position = position;
    let source = ai(list, object, module).last_command_source;
    if !can_enter_object(list, ctx, object, goal, source, true)? {
        if relationship(list, ctx, object, goal) == Relationship::Enemies
            && crate::ai::mood::is_able_to_attack(list, ctx, object)?
            && crate::ai::mood::is_able_to_attack_specific_object(list, ctx, object, goal, source)?
        {
            return Ok(EnterStatus::AttackGoal(goal, source));
        }
        return Ok(EnterStatus::Ended);
    }
    if list.objects[object].disabled_mask & (1 << DISABLED_HELD) != 0 {
        return Ok(EnterStatus::Ended);
    }
    // Only a move that arrived waits for a goal in the air; a failed one
    // (no path and none coming, as when a move out of the way that took the
    // enter's path ends) fails the state at once (`code == STATE_SUCCESS`,
    // ea-AIStates.cpp:6354).
    match internal_move_status(list, ctx, object, module)? {
        MoveStatus::Continue => return Ok(EnterStatus::Going),
        MoveStatus::Failed => return Ok(EnterStatus::Ended),
        MoveStatus::Arrived if goal_above && !self_above => return Ok(EnterStatus::Going),
        MoveStatus::Arrived => {}
    }
    let (o, g) = (&list.objects[object], &list.objects[goal]);
    let (dx, dy) = (o.position[0] - g.position[0], o.position[1] - g.position[1]);
    let radius = if g.geometry.geometry_type == GEOMETRY_BOX {
        g.geometry.minor_radius
    } else {
        g.geometry.major_radius
    };
    if dx * dx + dy * dy < radius * radius {
        crate::contain::add_entering(list, ctx, goal, object)?;
    }
    Ok(EnterStatus::Ended)
}

/// `AIEnterState::onExit`: no longer ignoring the goal, and the locomotor valid
/// only where it was.
pub(in crate::ai) fn clear_enter(state: &mut crate::module::AiState) {
    state.ignore_obstacle = INVALID_ID;
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags &= !ALLOW_INVALID_POSITION;
    }
}

/// The enter state ending ([`exit_move_to_idle`]).
pub(super) fn exit_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    clear_enter(ai_mut(list, object, module));
    exit_move_to_idle(list, ctx, object, module);
}
