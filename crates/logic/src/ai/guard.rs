// Based on EA's AIGuard.cpp and .h, AIStates.cpp and AIUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIGuardState` with its `AIGuardMachine`: the unit goes back to what it
//! guards, waits, attacks whatever comes near and whatever hits it, and
//! comes back; a template that guards by entering searches for something
//! it may enter (or, as a hijacker, an enemy vehicle to hijack) and runs an
//! `AIEnterState` for it. Nothing tells a unit of a crate to pick up (the
//! machine's crate state always ends).

use super::attack::{attack_step, exit_attack, is_immobile, is_out_of_ammo, on_enter, Step};
use super::jet::intercept_command;
use super::mood::{
    adjusted_vision_range, find_guard_target, is_able_to_attack, is_using_airborne_locomotor,
    DISABLED_SUBDUED,
};
use super::moving::{
    begin_enter, clear_enter, ending_move, enter_idle, exit_state_to_clear, internal_move_status,
    internal_on_enter, machine, new_move_to, update_enter_move, wake_up_now, EnterStatus,
    MoveStatus, FACTION_STRUCTURES,
};
use super::{ai, ai_mut};
use crate::contain::{has_contain, relationship};
use crate::game_logic::is_kind_of;
use crate::module::{
    AiCommand, AiStateId, CommandSource, GuardExit, GuardMode, GuardStage, GuardState, GuardTarget,
    GuardTargetType, ModuleState,
};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::partition::closest_object_to_position;
use crate::pathfind::destination::adjust_destination;
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::physics::is_doing_ground_movement;
use crate::player::Relationship;
use crate::upgrade::{controlling_player, module_data};
use crate::weapon::NO_MAX_SHOTS_LIMIT;
use iron_dunes_data::module::ModuleData;
use std::io;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
/// `OBJECT_STATUS_DECK_HEIGHT_OFFSET`.
const OBJECT_STATUS_DECK_HEIGHT_OFFSET: u128 = 1 << 29;
/// `DISABLED_UNMANNED`, as a mask.
const DISABLED_UNMANNED: u32 = 1 << 5;

/// What a guard state's update asks of its machine.
enum Status {
    Step(Step),
    Sleep(u32),
    /// `AIEnterState::update` found an enemy that took the goal and started
    /// an attack on it, which replaces the guard's state machine.
    AttackGoal(usize, CommandSource),
}

/// `Object::isMobile`: not `KINDOF_IMMOBILE` and not disabled in any way
/// (`ea-Object.cpp:2902-2911`, `ea-Object.h:583`).
fn is_mobile(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    !is_immobile(list, ctx, object) && list.objects[object].disabled_mask == 0
}

pub(super) fn guard(list: &mut ObjectList, object: usize, module: usize) -> &mut GuardState {
    match &mut machine(list, object, module).state {
        AiStateId::Guard(state) => state,
        _ => unreachable!("a guard"),
    }
}

/// `aiGuardPosition`, `aiGuardObject` and `aiGuardArea`, through
/// `aiDoCommand`, then their `private` forms: a unit that is not
/// `isMobile` (immobile, or disabled in any way) and a projectile ignore it
/// (`ea-AIUpdate.cpp:4040-4044, 4094-4098, 4120-4124`). The machine is
/// cleared and enters `AI_GUARD`. Before any of it, a unit whose AI has
/// `ForbidPlayerCommands` ignores a player's command
/// (`isAllowedToRespondToAiCommands`, `AIUpdate.cpp:2610-2615`), and so does
/// a railed transport (`RailedTransportAIUpdate::aiDoCommand`,
/// `RailedTransportAIUpdate.cpp:263-267`).
pub fn ai_guard(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: GuardTarget,
    mode: GuardMode,
    source: CommandSource,
) -> io::Result<()> {
    // `aiDoCommand`'s gate, after the overrides' own early work.
    if super::hunt::refuses_command(list, ctx, object, module, source) {
        return Ok(());
    }
    if source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands)
    {
        return Ok(());
    }
    if super::moving::railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    if intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::Guard(target, mode),
        source,
    )? {
        return Ok(());
    }
    clear_retaliation_for_guard(list, ctx, object, module)?;
    let thing = &ctx.things.templates[list.objects[object].template];
    if !is_mobile(list, ctx, object) || is_kind_of(thing, "PROJECTILE") {
        return Ok(());
    }
    // The `private` form's target: the type into `m_guardTargetType[1]`
    // if that is free, else into `[0]`, and what it names. An area's
    // center is its location too, and it guards no object.
    let kind = match target {
        GuardTarget::Position(position) => {
            ai_mut(list, object, module).location_to_guard = position;
            GuardTargetType::Location
        }
        GuardTarget::Object(id) => {
            ai_mut(list, object, module).object_to_guard = id;
            GuardTargetType::Object
        }
        GuardTarget::Area(area) => {
            let center = area_center(ctx, area).unwrap_or([0.0; 3]);
            let state = ai_mut(list, object, module);
            state.area_to_guard = Some(area);
            state.location_to_guard = center;
            state.object_to_guard = INVALID_ID;
            GuardTargetType::Area
        }
    };
    let slots = &mut ai_mut(list, object, module).guard_target_types;
    if slots[1] == GuardTargetType::None {
        slots[1] = kind;
    } else {
        slots[0] = kind;
    }
    // Leaving a guard state shifts the slots (`clearGuardTargetType`).
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    wake_up_now(list, ctx, object, module);
    ai_mut(list, object, module).last_command_source = source;
    // `AIGuardState::onEnter` guards what `m_guardTargetType[1]` names,
    // which need not be this command's target: a command to a unit
    // already in a guard state whose `[1]` was free loses its type to the
    // old state's `onExit`, and guards nothing (the origin, no area).
    let state = ai(list, object, module);
    let (position, target_to_guard, area) = match state.guard_target_types[1] {
        GuardTargetType::Location => (state.location_to_guard, INVALID_ID, None),
        GuardTargetType::Object => {
            let id = state.object_to_guard;
            (
                [0.0; 3],
                if list.find(id).is_some() {
                    id
                } else {
                    INVALID_ID
                },
                None,
            )
        }
        GuardTargetType::Area => ([0.0; 3], INVALID_ID, state.area_to_guard),
        GuardTargetType::None => ([0.0; 3], INVALID_ID, None),
    };
    let move_to = new_move_to(list, object, module, [0.0; 3], true);
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::Guard(Box::new(GuardState {
        target_to_guard,
        area,
        position,
        nemesis: INVALID_ID,
        mode,
        stage: GuardStage::Inner,
        next_scan_time: 0,
        guardee_pos: [0.0; 3],
        move_to,
        attack: None,
        exit: GuardExit::default(),
        tunnel_network: false,
        enter_goal: INVALID_ID,
        retaliate: false,
    }));
    // AIGuardState::onEnter: initDefaultState, then setState(AI_GUARD_RETURN).
    let first = enter_stage(list, ctx, object, module)?;
    let mut step = transitions(list, ctx, object, module, first)?;
    if step != Step::Failure {
        step = set_stage(list, ctx, object, module, GuardStage::Return)?;
    }
    if step != Step::Continue {
        leave(list, ctx, object, module)?;
    }
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `aiGuardObject` for a group's order (`AICMD_GUARD_OBJECT` through
/// `aiDoCommand`, then `AIUpdateInterface::privateGuardObject`,
/// `reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/AIUpdate.cpp:2799-2800,
/// 4092-4111`). `isAllowedToRespondToAiCommands` comes first (the dead, a
/// unit that takes no more commands, a computer's sleeping units and a
/// player's command to a unit that forbids them do not listen), then the
/// railed transport's player filter; [`ai_guard`] does the rest.
pub fn ai_guard_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    object_to_guard: usize,
    mode: GuardMode,
    source: CommandSource,
) -> io::Result<()> {
    if !super::face::allowed_to_respond(list, ctx, object, module, source) {
        return Ok(());
    }
    if super::moving::railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let target = GuardTarget::Object(list.objects[object_to_guard].id);
    ai_guard(list, ctx, object, module, target, mode, source)
}

/// `aiGuardRetaliate` (`reference/ea-AI.h:579`), through `aiDoCommand`,
/// then `AIUpdateInterface::privateGuardRetaliate`
/// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/AIUpdate.cpp:3463-3474`)
/// and `AIGuardRetaliateState::onEnter` (`AIStates.cpp:6845-6866`): the
/// machine is cleared and enters `AI_GUARD_RETALIATE`, whose default state
/// is `AI_GUARD_RETALIATE_ATTACK_AGGRESSOR`; the victim is its nemesis and
/// the object's position is what it guards. The current weapon is left
/// with no shot limit, as the command asks for `NO_MAX_SHOTS_LIMIT`.
pub fn ai_guard_retaliate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    victim: crate::object::ObjectId,
    position: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    if !super::combat_drop::allowed_to_respond_to_ai_commands(list, ctx, object, module, source) {
        return Ok(());
    }
    // `JetAIUpdate::aiDoCommand`: a parked jet keeps the order for after
    // it takes off.
    let command = AiCommand::GuardRetaliate { victim, position };
    if intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    let Some(victim) = list.find(victim) else {
        return Ok(());
    };
    exit_state_to_clear(list, ctx, object, module)?;
    let victim_id = list.objects[victim].id;
    wake_up_now(list, ctx, object, module);
    let move_to = new_move_to(list, object, module, [0.0; 3], true);
    let m = machine(list, object, module);
    m.goal_position = position;
    m.goal_object = victim_id;
    m.sleep_till = 0;
    m.state = AiStateId::Guard(Box::new(GuardState {
        target_to_guard: INVALID_ID,
        area: None,
        position,
        nemesis: victim_id,
        mode: GuardMode::Normal,
        stage: GuardStage::AttackAggressor,
        next_scan_time: 0,
        guardee_pos: [0.0; 3],
        move_to,
        attack: None,
        exit: GuardExit::default(),
        tunnel_network: false,
        enter_goal: INVALID_ID,
        retaliate: true,
    }));
    ai_mut(list, object, module).last_command_source = source;
    // `AIGuardRetaliateState::onEnter`'s `initDefaultState`.
    let step = enter_stage(list, ctx, object, module)?;
    let step = transitions(list, ctx, object, module, step)?;
    if step != Step::Continue {
        leave(list, ctx, object, module)?;
    }
    wake_up_now(list, ctx, object, module);
    // `privateGuardRetaliate` sets it after the state so that the attack
    // state's `onEnter` cannot reset it.
    let set = &mut list.objects[object].weapon_set;
    let current = set.current;
    if let Some(weapon) = set.weapons[current].as_mut() {
        weapon.max_shot_count = NO_MAX_SHOTS_LIMIT;
    }
    Ok(())
}

/// The state's success or failure: on to the outer machine's idle.
fn leave(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    on_exit(list, ctx, object, module)?;
    enter_idle(list, ctx, object, module);
    Ok(())
}

/// `aiDoCommand`'s guard cases (`AICMD_GUARD_POSITION`, `_OBJECT`,
/// `_TUNNEL_NETWORK` and `_AREA`, `ea-AIUpdate.cpp:2770-2833`): a unit in
/// `AI_GUARD_RETALIATE` has its machine cleared before the `private` form
/// runs, so retaliation's late `onExit` cannot undo the new guard. The
/// `private` forms then ignore a unit that is not `isMobile`, which leaves
/// such a unit with no current state: idle to `isInIdleState`
/// (`ea-StateMachine.h:267`), so the next damage nearby can recruit it to
/// retaliate again. `AIStateMachine::clear` (`ea-AIStates.cpp:1025-1035`):
/// `StateMachine::clear` runs the state's `onExit` and `internalClear`,
/// then the goal path goes and the AI is woken.
pub(super) fn clear_retaliation_for_guard(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let retaliating = ai(list, object, module)
        .machine
        .as_ref()
        .is_some_and(|m| matches!(&m.state, AiStateId::Guard(g) if g.retaliate));
    if !retaliating {
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.state = AiStateId::Stateless;
    m.goal_object = INVALID_ID;
    m.goal_position = [0.0; 3];
    m.goal_path.clear();
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIGuardState::onExit`: the machine goes, its state exiting. It, the
/// retaliation and tunnel-network guard states' alike, ends with
/// `clearGuardTargetType` (`AIStates.cpp:6789, 6936, 7067`):
/// `m_guardTargetType[0]` moves into `[1]`, and `[0]` is cleared.
pub(super) fn on_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if guard(list, object, module).tunnel_network {
        super::tunnel_guard::exit_stage(list, ctx, object, module)?;
    } else {
        exit_stage(list, ctx, object, module)?;
    }
    let slots = &mut ai_mut(list, object, module).guard_target_types;
    slots[1] = slots[0];
    slots[0] = GuardTargetType::None;
    Ok(())
}

/// `AIGuardMachine::getStdGuardRange`.
fn std_guard_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<f32> {
    adjusted_vision_range(list, ctx, object, module, true)
}

/// `AIGuardMachine::getStdGuardRange` for a client asking about any
/// object (`InGameUI::setRadiusCursor`'s guard area): 0 without an AI.
pub fn std_guard_range_of(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> f32 {
    crate::pathfind::ai_module(list, object)
        .and_then(|module| std_guard_range(list, ctx, object, module).ok())
        .unwrap_or(0.0)
}

/// What the unit guards from: where its object is, else its position.
fn guarded_position(list: &mut ObjectList, object: usize, module: usize) -> [f32; 3] {
    let state = guard(list, object, module);
    let (target, position) = (state.target_to_guard, state.position);
    match list.find(target) {
        Some(target) => list.objects[target].position,
        None => position,
    }
}

/// `PolygonTrigger::getCenterPoint`, on the ground.
fn area_center(ctx: &NewObjectContext<'_>, area: usize) -> Option<[f32; 3]> {
    let [x, y] = ctx.terrain?.polygon_triggers.get(area)?.center();
    Some([x, y, crate::terrain::ground_height(ctx.terrain, x, y)])
}

fn area_radius(ctx: &NewObjectContext<'_>, area: usize) -> f32 {
    ctx.terrain
        .and_then(|terrain| terrain.polygon_triggers.get(area))
        .map_or(0.0, |trigger| trigger.radius())
}

/// `AIGuardMachine::lookForInnerTarget`: the team's common target, else
/// the closest matching object in range of what is guarded. An enter guard
/// looks for something it may enter (and, with `HijackGuard`, an enemy
/// vehicle it may hijack) instead of something it may attack; any other
/// guard looks for the closest enemy it may attack. An area is only
/// searched shortly after objects move in or out of any.
fn look_for_inner_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    if !is_able_to_attack(list, ctx, object)? {
        return Ok(false);
    }
    let team = list.objects[object].team;
    if ctx.teams.prototypes[ctx.teams.teams[team].prototype]
        .template
        .attack_common_target
    {
        if let Some(victim) = super::hunt::team_target_object(list, ctx, team) {
            guard(list, object, module).nemesis = list.objects[victim].id;
            return Ok(true);
        }
    }
    let enter_guard = ctx.things.templates[list.objects[object].template].enter_guard;
    let mut pos = guarded_position(list, object, module);
    let mut range = std_guard_range(list, ctx, object, module)?;
    let state = guard(list, object, module);
    let (area, mode, retaliate) = (state.area, state.mode, state.retaliate);
    if let Some(area) = area {
        let check = list.frame_objects_changed_trigger_areas + ctx.ai_data.guard_enemy_scan_rate;
        if ctx.frame > check {
            return Ok(false);
        }
        range = area_radius(ctx, area);
        pos = area_center(ctx, area).unwrap_or(pos);
    }
    let flying_only = mode == GuardMode::FlyingUnitsOnly;
    let target = if enter_guard {
        find_enter_target(list, ctx, object, pos, range, area, flying_only)?
    } else if retaliate {
        find_retaliate_target(list, ctx, object, pos, range)?
    } else {
        find_guard_target(list, ctx, object, pos, range, area, flying_only)?
    };
    match target {
        Some(target) => {
            guard(list, object, module).nemesis = list.objects[target].id;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// The enter guard's half of `lookForInnerTarget`:
/// `PartitionFilterPossibleToEnter`, then `PartitionFilterRelationship`
/// (`ALLOW_ENEMIES` with `PartitionFilterPossibleToHijack` for a hijack
/// guard, otherwise `ALLOW_NEUTRAL`), then the map status, polygon and
/// flying filters, taking the closest by center on the ground.
fn find_enter_target(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
    range: f32,
    area: Option<usize>,
    flying_only: bool,
) -> io::Result<Option<usize>> {
    let thing = &ctx.things.templates[list.objects[object].template];
    let hijack = thing.hijack_guard;
    let trigger = area.and_then(|area| ctx.terrain?.polygon_triggers.get(area));
    closest_object_to_position(list, pos, range, |other| {
        if !can_enter_object(list, ctx, object, other, CommandSource::Ai, false)? {
            return Ok(false);
        }
        let relationship = relationship(list, ctx, object, other);
        if hijack {
            if relationship != Relationship::Enemies
                || !can_hijack_vehicle(list, ctx, object, other)
            {
                return Ok(false);
            }
        } else if relationship != Relationship::Neutral {
            return Ok(false);
        }
        if list.objects[other].off_map != list.objects[object].off_map {
            return Ok(false);
        }
        let [x, y, _] = list.objects[other].position;
        if trigger.is_some_and(|trigger| !trigger.point_in_trigger([x as i32, y as i32])) {
            return Ok(false);
        }
        Ok(!flying_only || is_using_airborne_locomotor(list, ctx, other))
    })
}

/// `AIGuardRetaliateMachine::lookForInnerTarget`'s attack branch: like the
/// ordinary guard's search but with `PartitionFilterRejectBuildings`
/// (`reference/ea-AIGuardRetaliate.cpp:225-310`,
/// `PartitionManager.cpp:4922-4977`). Structures are only enemies the
/// human owner may attack when they are base defenses or garrisoned and
/// able to attack.
fn find_retaliate_target(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
    range: f32,
) -> io::Result<Option<usize>> {
    crate::partition::closest_object_to_position(list, pos, range, |other| {
        if crate::contain::relationship(list, ctx, object, other) != Relationship::Enemies
            || list.objects[other].off_map != list.objects[object].off_map
        {
            return Ok(false);
        }
        if !super::mood::is_able_to_attack_specific_object(
            list,
            ctx,
            object,
            other,
            CommandSource::Ai,
        )? {
            return Ok(false);
        }
        retaliate_allow_building(list, ctx, object, other)
    })
}

/// `PartitionFilterRejectBuildings::allow` for a retaliating guard
/// ([`crate::ai::rejects_building`]).
fn retaliate_allow_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    Ok(!crate::ai::rejects_building(list, ctx, object, other)?)
}

/// `ActionManager::canHijackVehicle`: a live, enemy vehicle that is not an
/// aircraft or drone, and a hijack crate the object would like to use on
/// it. The action-shroud sub-check is not repeated here, as in the existing
/// enter checks in `moving`.
fn can_hijack_vehicle(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> bool {
    let them = &list.objects[other];
    if them.effectively_dead || relationship(list, ctx, object, other) != Relationship::Enemies {
        return false;
    }
    let thing = &ctx.things.templates[them.template];
    if !is_kind_of(thing, "VEHICLE") || is_kind_of(thing, "AIRCRAFT") || is_kind_of(thing, "DRONE")
    {
        return false;
    }
    let mine = &ctx.things.templates[list.objects[object].template];
    if !mine
        .behavior_modules
        .iter()
        .any(|module| module.name == b"ConvertToHijackedVehicleCrateCollide")
    {
        return false;
    }
    crate::collide::would_like_to_collide_with(list, ctx, object, other)
}

/// `ActionManager::canEnterObject`'s aircraft/airfield special case: a
/// deck-height aircraft at or below its carrier's deck cannot enter, nor
/// can one not above its own layer. Then only an airfield of the same
/// player that already holds its space, or can reserve one for its
/// template, lets it in. A `FlightDeckBehavior` is a
/// `ParkingPlaceBehaviorInterface` too, so both are asked in module order.
fn can_enter_airfield(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
) -> io::Result<bool> {
    let (o, pad) = (&list.objects[object], &list.objects[target]);
    if o.status & OBJECT_STATUS_DECK_HEIGHT_OFFSET != 0
        && crate::physics::carrier_deck_height(list, ctx, object) >= o.position[2]
    {
        return Ok(false);
    }
    // `Object::isAboveTerrain` measures against `getLayerHeight` clipped to
    // the object's layer.
    if crate::ai::height_above_terrain(list, ctx, object)? <= 0.0 {
        return Ok(false);
    }
    if controlling_player(list, ctx, object) != controlling_player(list, ctx, target) {
        return Ok(false);
    }
    for m in 0..pad.modules.len() {
        match module_data(list, ctx, target, m) {
            Some(ModuleData::ParkingPlaceBehavior(_)) => {
                if crate::parking_place::has_reserved_space(list, target, m, o.id) {
                    return Ok(true);
                }
                if crate::parking_place::should_reserve_door_when_queued(ctx, o.template)
                    && crate::parking_place::has_available_space_for(
                        list, ctx, target, m, o.template,
                    )
                {
                    return Ok(true);
                }
            }
            Some(ModuleData::FlightDeckBehavior(_)) => {
                let ModuleState::Ai(ai) = &pad.modules[m].state else {
                    continue;
                };
                let Some(deck) = ai.flight_deck.as_ref() else {
                    continue;
                };
                if crate::flight_deck::has_reserved_space(deck, o.id) {
                    return Ok(true);
                }
                if crate::flight_deck::should_reserve_door_when_queued()
                    && crate::flight_deck::has_available_space_for(list, target, m)
                {
                    return Ok(true);
                }
            }
            _ => {}
        }
    }
    Ok(false)
}

/// `ActionManager`'s `isObjectShroudedForAction`: a human player's unit,
/// asked by anything but a script, cannot act on a target fogged or worse
/// for its player.
fn is_shrouded_for_action(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
    source: CommandSource,
) -> bool {
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].player_type == crate::player::PlayerType::Human
        && source != CommandSource::Script
        && crate::partition::is_fogged_for(list, ctx, object, target)
}

/// `ActionManager::canEnterObject`: not the dead, nor, for a human
/// player's unit asked by anything but a script, a goal fogged or worse
/// for it (`isObjectShroudedForAction`); not what is under construction or
/// sold; no mob, cargo plane, structure or immobile object, nor at what a
/// microwave tank subdues. Infantry may take over an unmanned vehicle. A
/// unit with a crate's collide module may want to collide with the goal
/// instead, and an aircraft may only enter an airfield that holds or can
/// reserve a place for it. It must have a contain: a heal pad wants the
/// hurt, another player's container must be empty of all but stealthed
/// riders (whose capacity is not checked) and not a faction structure; then
/// the unit must be transportable, and the container valid.
pub fn can_enter_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
    source: CommandSource,
    check_capacity: bool,
) -> io::Result<bool> {
    let (o, pad) = (&list.objects[object], &list.objects[target]);
    let (thing, pad_thing) = (
        &ctx.things.templates[o.template],
        &ctx.things.templates[pad.template],
    );
    if object == target
        || pad.effectively_dead
        || is_shrouded_for_action(list, ctx, object, target, source)
        || o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
        || pad.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0
        || is_kind_of(thing, "IGNORED_IN_GUI")
        || is_kind_of(thing, "MOB_NEXUS")
        || is_kind_of(pad_thing, "IGNORED_IN_GUI")
        || pad.disabled_mask & DISABLED_SUBDUED != 0
        || is_kind_of(thing, "STRUCTURE")
        || is_kind_of(thing, "IMMOBILE")
    {
        return Ok(false);
    }
    if is_kind_of(thing, "INFANTRY")
        && pad.disabled_mask & DISABLED_UNMANNED != 0
        && !is_kind_of(thing, "REJECT_UNMANNED")
    {
        return Ok(true);
    }
    if is_kind_of(thing, "AIRCRAFT") && is_kind_of(pad_thing, "FS_AIRFIELD") {
        return can_enter_airfield(list, ctx, object, target);
    }
    if crate::collide::would_like_to_collide_with(list, ctx, object, target) {
        return Ok(true);
    }
    if !has_contain(list, ctx, target) {
        return Ok(false);
    }
    let is_heal = (0..pad.modules.len()).any(|m| {
        matches!(
            module_data(list, ctx, target, m),
            Some(ModuleData::HealContain(_))
        )
    });
    if is_heal {
        if let Some(body) = o.body.and_then(|b| match &o.modules[b].state {
            ModuleState::ActiveBody(body) => Some(body),
            _ => None,
        }) {
            if body.current_health == body.max_health {
                return Ok(false);
            }
        }
    }
    let mut check_capacity = check_capacity;
    if controlling_player(list, ctx, target) != controlling_player(list, ctx, object) {
        let is_stealthed = |x: &crate::object::Object| {
            is_kind_of(&ctx.things.templates[x.template], "STEALTH_GARRISON")
        };
        let riders = || {
            list.rider_candidates
                .candidates(target)
                .iter()
                .map(|&r| &list.objects[r])
                .filter(|x| x.contained_by == Some(target))
        };
        if riders().any(|x| !is_stealthed(x))
            || FACTION_STRUCTURES.iter().any(|k| is_kind_of(pad_thing, k))
        {
            return Ok(false);
        }
        if riders().next().is_some() {
            check_capacity = false;
        }
    }
    if check_capacity && thing.transport_slot_count == 0 {
        return Ok(false);
    }
    crate::contain::is_valid_for_entering(list, ctx, target, object, check_capacity)
}

/// `hasAttackedMeAndICanReturnFire`, which forgets the attacker either way.
pub(super) fn has_attacked_me(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<bool> {
    let Some(attacker) = crate::body::clearable_last_attacker(&list.objects[object]) else {
        return Ok(false);
    };
    crate::body::clear_last_attacker(&mut list.objects[object]);
    let Some(target) = list.find(attacker) else {
        return Ok(false);
    };
    if crate::contain::relationship(list, ctx, object, target) != Relationship::Enemies
        || list.objects[target].effectively_dead
        || !is_able_to_attack(list, ctx, object)?
    {
        return Ok(false);
    }
    super::mood::is_able_to_attack_specific_object(list, ctx, object, target, CommandSource::Ai)
}

/// The states' transitions: on success and on failure. `None` is
/// `EXIT_MACHINE_WITH_SUCCESS`, only `AIGuardRetaliateIdleState`'s failure.
fn next_stage(stage: GuardStage, step: Step, retaliate: bool) -> Option<GuardStage> {
    let success = step == Step::Success;
    let next = match stage {
        GuardStage::Inner => GuardStage::Outer,
        GuardStage::Return if success => GuardStage::Idle,
        GuardStage::Return => GuardStage::Inner,
        GuardStage::Idle if success => GuardStage::Inner,
        GuardStage::Idle if retaliate => return None,
        GuardStage::Idle => GuardStage::Return,
        GuardStage::Outer => GuardStage::GetCrate,
        GuardStage::GetCrate => GuardStage::Return,
        GuardStage::AttackAggressor if retaliate => GuardStage::Return,
        GuardStage::AttackAggressor => GuardStage::Inner,
    };
    Some(next)
}

/// `friend_checkForTransitions`: a state that ended goes on to its next,
/// and one that goes on looks for an attacker, if it is one that does. The
/// retaliate machine only checks for one from its return and idle states,
/// and its idle state's failure exits the machine (`EXIT_MACHINE_WITH_SUCCESS`).
fn transitions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    step: Step,
) -> io::Result<Step> {
    let base = list.transition_depth;
    let result = transitions_from(list, ctx, object, module, step, base);
    list.transition_depth = base;
    result
}

/// Each step is one nested check of the shared depth, entered inside the
/// one before; the next stage's entering (and any machine it sets) runs
/// at that depth.
fn transitions_from(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    mut step: Step,
    base: u32,
) -> io::Result<Step> {
    for depth in base + 1..crate::ai::attack::MAX_TRANSITION_DEPTH {
        list.transition_depth = depth;
        let state = guard(list, object, module);
        let (stage, retaliate) = (state.stage, state.retaliate);
        crate::trace_obj!(
            ctx.frame,
            list.objects[object].id,
            "guard transition depth {depth} stage {stage:?} step {step:?}"
        );
        let next = if step == Step::Continue {
            let notices = if retaliate {
                matches!(stage, GuardStage::Return | GuardStage::Idle)
            } else {
                matches!(
                    stage,
                    GuardStage::Inner | GuardStage::Return | GuardStage::Idle
                )
            };
            let attacked = notices && has_attacked_me(list, ctx, object)?;
            if !attacked {
                return Ok(Step::Continue);
            }
            GuardStage::AttackAggressor
        } else {
            let Some(next) = next_stage(stage, step, retaliate) else {
                return Ok(Step::Success);
            };
            next
        };
        exit_stage(list, ctx, object, module)?;
        guard(list, object, module).stage = next;
        step = enter_stage(list, ctx, object, module)?;
    }
    Ok(Step::Failure)
}

/// `internalSetState`.
fn set_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    stage: GuardStage,
) -> io::Result<Step> {
    exit_stage(list, ctx, object, module)?;
    guard(list, object, module).stage = stage;
    let step = enter_stage(list, ctx, object, module)?;
    transitions(list, ctx, object, module, step)
}

/// The attack of `AIGuardInnerState`, `AIGuardOuterState` and
/// `AIGuardAttackAggressorState`: anything but its going on is success.
fn enter_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    exit: GuardExit,
) -> io::Result<Step> {
    let state = guard(list, object, module);
    state.exit = exit;
    let nemesis = state.nemesis;
    Ok(match on_enter(list, ctx, object, module, nemesis)? {
        Step::Continue => Step::Continue,
        _ => Step::Success,
    })
}

/// The stage's `onEnter`.
fn enter_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let now = ctx.frame;
    let data = ctx.ai_data;
    let state = guard(list, object, module);
    let (stage, nemesis, mode, area, retaliate) = (
        state.stage,
        state.nemesis,
        state.mode,
        state.area,
        state.retaliate,
    );
    match stage {
        GuardStage::Inner => {
            if ctx.things.templates[list.objects[object].template].enter_guard {
                // `AIGuardInnerState::onEnter`: an enter guard creates an
                // `AIEnterState` on the machine for its nemesis and, if the
                // entry can start, holds the guard in this stage while that
                // state moves and enters. A missing goal or a failed entry
                // is success, and the guard goes on.
                let Some(nemesis) = list.find(nemesis) else {
                    return Ok(Step::Success);
                };
                let id = list.objects[nemesis].id;
                machine(list, object, module).goal_object = id;
                guard(list, object, module).enter_goal = id;
                let entered = begin_enter(list, ctx, object, module, nemesis)?;
                return Ok(match entered {
                    Some(move_to) => {
                        guard(list, object, module).move_to = move_to;
                        Step::Continue
                    }
                    None => Step::Success,
                });
            }
            let center = guarded_position(list, object, module);
            if list.find(nemesis).is_none() {
                return Ok(Step::Success);
            }
            let range = std_guard_range(list, ctx, object, module)?;
            // `AIGuardRetaliateInnerState` uses 1.5 times the standard
            // guard range; the plain guard uses it as is.
            let radius = if retaliate { 1.5 * range } else { range };
            enter_attack(
                list,
                ctx,
                object,
                module,
                GuardExit {
                    center,
                    radius_sqr: radius * radius,
                    give_up_frame: 0,
                    expires: false,
                },
            )
        }
        GuardStage::Outer => {
            // The retaliate machine's pursuit check is commented out in
            // the original, so a WithoutPursuit mode does not end it.
            if !retaliate && mode == GuardMode::WithoutPursuit {
                return Ok(Step::Success);
            }
            let mut center = guarded_position(list, object, module);
            if list.find(nemesis).is_none() {
                return Ok(Step::Success);
            }
            let mut range = adjusted_vision_range(list, ctx, object, module, false)?;
            if retaliate {
                range = 0.67 * (range + std_guard_range(list, ctx, object, module)?);
            } else if let Some(area) = area {
                range = range.max(area_radius(ctx, area));
                center = area_center(ctx, area).unwrap_or(center);
            }
            enter_attack(
                list,
                ctx,
                object,
                module,
                GuardExit {
                    center,
                    radius_sqr: range * range,
                    give_up_frame: now + data.guard_chase_unit_frames,
                    expires: true,
                },
            )
        }
        GuardStage::AttackAggressor if retaliate => {
            // `AIGuardRetaliateAttackAggressorState::onEnter`: only when
            // the nemesis is gone does the last damage source replace it,
            // and only if that damage was not healing and its source is an
            // enemy.
            let mut nemesis = nemesis;
            if list.find(nemesis).is_none() {
                if let Some(body) = crate::body::active_body_data(&list.objects[object]) {
                    if body.last_damage_source != INVALID_ID
                        && iron_dunes_data::armor::DAMAGE_TYPE_NAMES[body.last_damage_type]
                            != "HEALING"
                    {
                        if let Some(source) = list.find(body.last_damage_source) {
                            if crate::contain::relationship(list, ctx, object, source)
                                == Relationship::Enemies
                            {
                                nemesis = list.objects[source].id;
                                guard(list, object, module).nemesis = nemesis;
                            }
                        }
                    }
                }
            }
            if list.find(nemesis).is_none() {
                return Ok(Step::Success);
            }
            let center = guarded_position(list, object, module);
            let range = adjusted_vision_range(list, ctx, object, module, false)?
                + std_guard_range(list, ctx, object, module)?;
            enter_attack(
                list,
                ctx,
                object,
                module,
                GuardExit {
                    center,
                    radius_sqr: range * range,
                    give_up_frame: now + data.guard_chase_unit_frames,
                    expires: true,
                },
            )
        }
        GuardStage::AttackAggressor => {
            let source = crate::body::last_damage_source(&list.objects[object]);
            if source != INVALID_ID {
                guard(list, object, module).nemesis = source;
            }
            let nemesis = guard(list, object, module).nemesis;
            if list.find(nemesis).is_none() {
                return Ok(Step::Success);
            }
            let center = guarded_position(list, object, module);
            let range = std_guard_range(list, ctx, object, module)?;
            enter_attack(
                list,
                ctx,
                object,
                module,
                GuardExit {
                    center,
                    radius_sqr: range * range,
                    give_up_frame: now + data.guard_chase_unit_frames,
                    expires: true,
                },
            )
        }
        GuardStage::Return => {
            crate::trace_obj!(
                ctx.frame,
                list.objects[object].id,
                "guard enter Return retaliate {}",
                guard(list, object, module).retaliate
            );
            let rate = data.guard_enemy_return_scan_rate as i32;
            guard(list, object, module).next_scan_time =
                now + ctx.random.inclusive_i32(0, rate) as u32;
            let mut goal = guarded_position(list, object, module);
            if let Some(center) = area.and_then(|area| area_center(ctx, area)) {
                goal = center;
            }
            let state = ai(list, object, module).clone();
            if is_doing_ground_movement(list, ctx, object, &state)? {
                adjust_destination(list, ctx, object, &mut goal)?;
            }
            let mut move_to = new_move_to(list, object, module, goal, true);
            internal_on_enter(list, ctx, object, module, &mut move_to)?;
            guard(list, object, module).move_to = move_to;
            Ok(Step::Continue)
        }
        GuardStage::Idle => {
            // AIGuardPickUpCrateState::onEnter's scan rate draw is its own.
            let rate = data.guard_enemy_scan_rate as i32;
            guard(list, object, module).next_scan_time =
                now + ctx.random.inclusive_i32(0, rate) as u32;
            Ok(Step::Continue)
        }
        // checkForCrateToPickup: no crate, so we're done.
        GuardStage::GetCrate => {
            super::check_for_crate_to_pickup(list, object, module);
            Ok(Step::Success)
        }
    }
}

/// The stage's `onExit`.
fn exit_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let state = guard(list, object, module);
    let (stage, attacking) = (state.stage, state.attack.is_some());
    if attacking {
        exit_attack(list, ctx, object, module)?;
        guard(list, object, module).attack = None;
    }
    match stage {
        GuardStage::Inner | GuardStage::AttackAggressor => {
            if stage == GuardStage::Inner
                && ctx.things.templates[list.objects[object].template].enter_guard
            {
                // `AIGuardInnerState::onExit` with its `AIEnterState`: stop
                // ignoring the goal, drop the move and forget the goal.
                clear_enter(ai_mut(list, object, module));
                ending_move(ai_mut(list, object, module));
                guard(list, object, module).enter_goal = INVALID_ID;
            }
            let team = list.objects[object].team;
            super::hunt::set_team_target_object(list, ctx, team, None);
        }
        GuardStage::Return => ending_move(ai_mut(list, object, module)),
        GuardStage::Outer | GuardStage::Idle | GuardStage::GetCrate => {}
    }
    Ok(())
}

/// `ExitConditions::shouldExit`, `GuardRetaliateExitConditions::shouldExit`
/// and `TunnelNetworkExitConditions::shouldExit`: a guard attack gives up
/// when its goal is gone (`ATTACK_ExitIfNoUnitFound`), its duration is over
/// (`ATTACK_ExitIfExpiredDuration`, which the port keeps as `expires`), its
/// target leaves the stage's radius (`ATTACK_ExitIfOutsideRadius`), or, for
/// the retaliate machine, the unit itself passes the standard guard range.
/// The tunnel network guard gives up only when its time is over. Retail's
/// `m_conditionsToConsider` mask is not in `GuardExit`: every non-tunnel
/// guard stage includes the no-unit and outside-radius conditions, `expires`
/// is its expired-duration flag, and the tunnel network machine tests only
/// the expiry.
///
/// The guard state's update and `AIAttackState::onEnter` both call this; the
/// latter installs the attack it is about to enter first, so the exit
/// conditions read that attack's goal.
pub(super) fn should_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    now: u32,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let state = guard(list, object, module);
    let Some(attack) = state.attack.as_ref() else {
        return Ok(false);
    };
    let goal = attack.goal;
    let exit = state.exit;
    let (retaliate, tunnel) = (state.retaliate, state.tunnel_network);

    // `TunnelNetworkExitConditions::shouldExit`: the expiry alone, whatever
    // the goal is doing.
    if tunnel {
        return Ok(now >= exit.give_up_frame);
    }
    // `ATTACK_ExitIfNoUnitFound`.
    let Some(goal) = list.find(goal) else {
        return Ok(true);
    };
    // `ATTACK_ExitIfExpiredDuration`.
    if exit.expires && now >= exit.give_up_frame {
        return Ok(true);
    }
    // `ATTACK_ExitIfOutsideRadius`.
    let [x, y, _] = list.objects[goal].position;
    let (dx, dy) = (x - exit.center[0], y - exit.center[1]);
    if dx * dx + dy * dy > exit.radius_sqr {
        return Ok(true);
    }
    if retaliate {
        // `GuardRetaliateExitConditions`: never go beyond the standard
        // guard radius.
        let [x, y, _] = list.objects[object].position;
        let (dx, dy) = (x - exit.center[0], y - exit.center[1]);
        let range = std_guard_range(list, ctx, object, module)?;
        if dx * dx + dy * dy > range * range {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The stage's `update`.
fn update_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Status> {
    let now = ctx.frame;
    let data = ctx.ai_data;
    let stage = guard(list, object, module).stage;
    match stage {
        GuardStage::Inner | GuardStage::Outer | GuardStage::AttackAggressor => {
            if stage == GuardStage::Inner
                && ctx.things.templates[list.objects[object].template].enter_guard
            {
                let goal = guard(list, object, module).enter_goal;
                return Ok(match update_enter_move(list, ctx, object, module, goal)? {
                    EnterStatus::Going => Status::Step(Step::Continue),
                    EnterStatus::Ended => Status::Step(Step::Success),
                    EnterStatus::AttackGoal(goal, source) => Status::AttackGoal(goal, source),
                });
            }
            if guard(list, object, module).attack.is_none() {
                return Ok(Status::Step(Step::Success));
            }
            let target = guard(list, object, module).target_to_guard;
            if let Some(target) = list.find(target) {
                let position = list.objects[target].position;
                guard(list, object, module).exit.center = position;
            }
            if stage == GuardStage::Outer {
                let goal = guard(list, object, module)
                    .attack
                    .as_ref()
                    .map_or(INVALID_ID, |a| a.goal);
                if let Some(goal) = list.find(goal) {
                    let position = list.objects[goal].position;
                    let center = guard(list, object, module).exit.center;
                    let d = [
                        center[0] - position[0],
                        center[1] - position[1],
                        center[2] - position[2],
                    ];
                    let range = std_guard_range(list, ctx, object, module)?;
                    if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= range * range {
                        guard(list, object, module).exit.give_up_frame =
                            now + data.guard_chase_unit_frames;
                    }
                }
            }
            if should_exit(list, ctx, now, object, module)? {
                return Ok(Status::Step(Step::Success));
            }
            Ok(Status::Step(attack_step(list, ctx, object, module)?))
        }
        GuardStage::Return => {
            if now >= guard(list, object, module).next_scan_time {
                guard(list, object, module).next_scan_time =
                    now + data.guard_enemy_return_scan_rate;
                if look_for_inner_target(list, ctx, object, module)? {
                    return Ok(Status::Step(Step::Failure));
                }
            }
            Ok(Status::Step(
                match internal_move_status(list, ctx, object, module)? {
                    MoveStatus::Continue => Step::Continue,
                    MoveStatus::Arrived => Step::Success,
                    MoveStatus::Failed => Step::Failure,
                },
            ))
        }
        GuardStage::Idle => {
            let next = guard(list, object, module).next_scan_time;
            if now < next {
                return Ok(Status::Sleep(next - now));
            }
            let next = now + data.guard_enemy_scan_rate;
            guard(list, object, module).next_scan_time = next;
            // A crate this unit made: `setState(AI_GUARD_GET_CRATE)`, whose
            // entering finds none and goes back to guarding
            // (`ea-AIGuard.cpp:730-734`). The sleep is the idle state's own
            // scan time, drawn again if it was entered anew.
            if super::ai(list, object, module).crate_created != INVALID_ID {
                set_stage(list, ctx, object, module, GuardStage::GetCrate)?;
                // `updateStateMachine` ignores a sleep from an update that
                // changed the current state and continues instead, so the
                // new state runs at once (`ea-StateMachine.cpp:446-455`).
                // Back in this idle state, the sleep stands, to its newly
                // drawn scan time.
                let state = guard(list, object, module);
                if state.stage != GuardStage::Idle {
                    return Ok(Status::Step(Step::Continue));
                }
                return Ok(Status::Sleep(state.next_scan_time.saturating_sub(now)));
            }
            if look_for_inner_target(list, ctx, object, module)? {
                return Ok(Status::Step(Step::Success));
            }
            // `AIGuardRetaliateIdleState::update` fails as soon as its scan
            // finds no one, ending the machine, and has no guardee to follow.
            if guard(list, object, module).retaliate {
                return Ok(Status::Step(Step::Failure));
            }
            let target = guard(list, object, module).target_to_guard;
            if let Some(target) = list.find(target) {
                let position = list.objects[target].position;
                let state = guard(list, object, module);
                let limit = 4.0 * PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F;
                let delta_x = state.guardee_pos[0] - position[0];
                let delta_y = state.guardee_pos[1] - position[1];
                if delta_x * delta_x > limit || delta_y * delta_y > limit {
                    state.guardee_pos = position;
                    return Ok(Status::Step(Step::Failure));
                }
            }
            Ok(Status::Sleep(next - now))
        }
        GuardStage::GetCrate => Ok(Status::Step(Step::Success)),
    }
}

/// `AIGuardState::update`, with `updateStateMachine` of its machine; the
/// frames to sleep, for a state that sleeps with no attacker to answer.
pub(super) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<u32>> {
    if guard(list, object, module).tunnel_network {
        return super::tunnel_guard::update(list, ctx, object, module);
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    if ai(list, object, module).jet.is_some()
        && is_out_of_ammo(list, ctx, object)
        && !is_kind_of(thing, "PROJECTILE")
        && !thing.enter_guard
    {
        leave(list, ctx, object, module)?;
        return Ok(None);
    }
    let step = match update_stage(list, ctx, object, module)? {
        Status::AttackGoal(goal, source) => {
            super::attack::attack_object_from(list, ctx, object, module, goal, source)?;
            return Ok(None);
        }
        Status::Sleep(frames) if frames > 0 => {
            if has_attacked_me(list, ctx, object)? {
                let step = set_stage(list, ctx, object, module, GuardStage::AttackAggressor)?;
                if step != Step::Continue {
                    leave(list, ctx, object, module)?;
                }
                return Ok(None);
            }
            return Ok(Some(frames));
        }
        Status::Sleep(_) => Step::Continue,
        Status::Step(step) => step,
    };
    if transitions(list, ctx, object, module, step)? != Step::Continue {
        leave(list, ctx, object, module)?;
    }
    Ok(None)
}
