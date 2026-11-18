// Based on EA's ChinookAIUpdate.cpp, AIStates.cpp and AIUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A Chinook's combat drop: `MOVE_TO_COMBAT_DROP` (`ChinookMoveToBldgState`)
//! flies over the target, high enough above a building; `DO_COMBAT_DROP`
//! (`ChinookCombatDropState`) holds it there while its riders that can rappel
//! go down its ropes; each rappeller's `AI_RAPPEL_INTO` (`AIRappelState`)
//! lowers it to the ground or onto the building, where it clears out up to two
//! enemies inside (dying itself if it takes two) and goes in, or is set down
//! beside a building it cannot enter. The ropes themselves are drawables; only
//! their lengths, which time the drops, are kept.

use super::moving::{
    enter_idle, exit_state_to_clear, internal_move_status, internal_on_enter, machine, new_move_to,
    update_move_to_goal, wake_up_now, MoveStatus,
};
use super::{ai, ai_mut, layer_height};
use crate::art::{object_transform, pristine_bone_transforms, Matrix3D};
use crate::collide::max_height_above_position;
use crate::contain::has_contain;
use crate::game_logic::is_kind_of;
use crate::locomotor::ULTRA_ACCURATE;
use crate::minefield::bounding_circle_radius;
use crate::module::{AiStateId, ChinookFlightStatus, CommandSource, ModuleState, FAST_AS_POSSIBLE};
use crate::object::{
    set_layer, NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::is_fogged_for;
use crate::pathfind::layer::highest_healthy_layer_for_destination;
use crate::physics::physics_module;
use crate::player::PlayerType;
use crate::properties::DISABLED_HELD;
use crate::terrain::ground_height;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::{ChinookAiUpdateModuleData, ModuleData};
use std::io;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: f32 = 30.0;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
/// `OBJECT_STATUS_DECK_HEIGHT_OFFSET`.
const OBJECT_STATUS_DECK_HEIGHT_OFFSET: u128 = 1 << 29;

/// `DISABLED_SUBDUED` and `DISABLED_UNMANNED`, as the bit indices
/// `Object::isDisabledByType` uses.
const DISABLED_SUBDUED: u32 = 10;
const DISABLED_UNMANNED: u32 = 5;

/// `ChinookMoveToBldgState`'s own: the preferred heights it changes between
/// and the height it must reach.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveToBuildingState {
    pub move_to: crate::module::MoveToState,
    pub old_preferred_height: f32,
    pub new_preferred_height: f32,
    pub dest_z: f32,
}

/// `ChinookCombatDropState::RopeInfo`, without its drawable.
#[derive(Debug, Clone, PartialEq)]
pub struct Rope {
    pub drop_start: Matrix3D,
    pub rope_speed: f32,
    pub rope_len: f32,
    pub rope_len_max: f32,
    pub next_drop_time: u32,
    pub rappellers: Vec<ObjectId>,
}

/// `AIRappelState`'s own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RappelState {
    pub rappel_rate: f32,
    pub dest_z: f32,
    pub target_is_bldg: bool,
}

fn chinook_data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
) -> &'a ChinookAiUpdateModuleData {
    match module_data(list, ctx, object, module) {
        Some(ModuleData::ChinookAiUpdate(d)) => d,
        _ => unreachable!("a Chinook's AI module"),
    }
}

/// `ChinookAIUpdateModuleData::m_rappelSpeed`: as read, or half the gravity's
/// pull over a second.
fn rappel_speed(ctx: &NewObjectContext<'_>, d: &ChinookAiUpdateModuleData) -> f32 {
    d.rappel_speed
        .unwrap_or(ctx.minefield.gravity.abs() * LOGICFRAMES_PER_SECOND * 0.5)
}

/// `getPotentialRappeller`: the first rider that can rappel.
fn potential_rappeller(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    crate::ai::group::rider_list(list, ctx, object)
        .into_iter()
        .find(|&rider| {
            is_kind_of(
                &ctx.things.templates[list.objects[rider].template],
                "CAN_RAPPEL",
            )
        })
}

/// `AIUpdateInterface::isAllowedToRespondToAiCommands`: the dead, a computer
/// player's sleeping units and a player's command to a module that forbids
/// them are ignored before any command is stored or dispatched.
pub(crate) fn allowed_to_respond_to_ai_commands(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> bool {
    if list.objects[object].effectively_dead {
        return false;
    }
    if super::moving::is_computer_controlled(list, ctx, object)
        && ai(list, object, module).attitude == super::AI_SLEEP
    {
        return false;
    }
    !(source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands))
}

/// `aiCombatDrop` through `aiDoCommand`: a Chinook's own drop state machine,
/// or `AIUpdateInterface::privateCombatDrop`'s default, which empties the
/// object's container and leaves its AI alone.
pub(crate) fn ai_combat_drop(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: Option<usize>,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    if !allowed_to_respond_to_ai_commands(list, ctx, object, module, source) {
        return Ok(());
    }
    // `RailedTransportAIUpdate::aiDoCommand`: a player's commands other than
    // execute-transit and evacuate are ignored; a combat drop is one.
    if source == CommandSource::Player
        && matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::RailedTransportAiUpdate(_))
        )
    {
        return Ok(());
    }
    let id = target.map_or(INVALID_ID, |t| list.objects[t].id);
    let command = crate::module::AiCommand::CombatDrop { target: id, pos };
    if super::jet::intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    private_combat_drop(list, ctx, object, module, target, pos, source)
}

/// `ActionManager::canEnterObject`'s aircraft/`FS_AIRFIELD` special case, as
/// `guard::can_enter_airfield` ports it: a deck-height aircraft at or below
/// its carrier's deck cannot enter, nor can one not above its own layer.
/// Then only an airfield of the same player that already holds its space, or
/// can reserve one for its template, lets it in. A `FlightDeckBehavior` is a
/// `ParkingPlaceBehaviorInterface` too, so both are asked in module order.
fn can_combat_drop_into_airfield(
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

/// `ActionManager::canEnterObject` in its `COMBATDROP_INTO` mode: the usual
/// enter checks up to the container, including a human's order at a fogged
/// target, then only that the building is not a faction structure. Unlike an
/// ordinary enter, a combat drop does not ask whether the container would
/// accept the Chinook or has room for it.
fn can_combat_drop_into(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
) -> io::Result<bool> {
    let (o, pad) = (&list.objects[object], &list.objects[target]);
    let (thing, pad_thing) = (
        &ctx.things.templates[o.template],
        &ctx.things.templates[pad.template],
    );
    if object == target || pad.effectively_dead {
        return Ok(false);
    }
    // `isObjectShroudedForAction`: what is fogged or worse for a human's
    // player cannot be acted on, before anything else is looked at.
    if ctx.players.players[controlling_player(list, ctx, object)].player_type == PlayerType::Human
        && is_fogged_for(list, ctx, object, target)
    {
        return Ok(false);
    }
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
        || pad.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0
        || is_kind_of(thing, "IGNORED_IN_GUI")
        || is_kind_of(thing, "MOB_NEXUS")
        || is_kind_of(pad_thing, "IGNORED_IN_GUI")
        || pad.disabled_mask & (1u32 << DISABLED_SUBDUED) != 0
        || is_kind_of(thing, "STRUCTURE")
        || is_kind_of(thing, "IMMOBILE")
    {
        return Ok(false);
    }
    // Any infantry may take over an unmanned vehicle.
    if is_kind_of(thing, "INFANTRY")
        && pad.disabled_mask & (1u32 << DISABLED_UNMANNED) != 0
        && !is_kind_of(thing, "REJECT_UNMANNED")
    {
        return Ok(true);
    }
    if is_kind_of(thing, "AIRCRAFT") && is_kind_of(pad_thing, "FS_AIRFIELD") {
        return can_combat_drop_into_airfield(list, ctx, object, target);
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
    Ok(!super::moving::FACTION_STRUCTURES
        .iter()
        .any(|kind| is_kind_of(pad_thing, kind)))
}

/// `AIUpdateInterface::privateCombatDrop`, virtual: the default empties
/// whichever container the object has, and `ChinookAIUpdate`'s override is a
/// player's order into a building must be one it could carry out, dropping at
/// a place moving the place clear of structures. Then
/// `setMyState(MOVE_TO_COMBAT_DROP)`. The gate is repeated here because a jet
/// reconstitutes a pending command through this call, as `aiDoCommand` would.
pub(crate) fn private_combat_drop(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: Option<usize>,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    if !allowed_to_respond_to_ai_commands(list, ctx, object, module, source) {
        return Ok(());
    }
    if ai(list, object, module).chinook.is_none() {
        // `getContain()->removeAllContained(FALSE)`: the virtual dispatch over
        // a transport, garrison, overlord, tunnel, cave or heal container.
        return crate::contain::evacuate_all(list, ctx, &[object]);
    }
    if source == CommandSource::Player {
        if let Some(target) = target {
            if !can_combat_drop_into(list, ctx, object, target)? {
                return Ok(());
            }
        }
    }
    let mut local = pos;
    if target.is_none() {
        let radius = bounding_circle_radius(&list.objects[object].geometry) * 100.0;
        if let Some(found) = crate::build_assistant::find_position_around(
            list,
            ctx,
            local,
            radius,
            crate::build_assistant::ANY_Z_DELTA,
            None,
        )? {
            local = found;
        }
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let id = target.map_or(INVALID_ID, |t| list.objects[t].id);
    let m = machine(list, object, module);
    m.goal_object = id;
    m.goal_position = local;
    m.sleep_till = 0;
    ai_mut(list, object, module).last_command_source = source;
    enter_move_to_building(list, ctx, object, module)
}

/// `ChinookMoveToBldgState::onEnter`, then `AIMoveToState::onEnter`: over a
/// living structure it flies at least the drop height above the roof.
fn enter_move_to_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let d = chinook_data(list, ctx, object, module);
    super::jet::set_locomotor_flags(list, object, module, ULTRA_ACCURATE, 0);
    let state = ai(list, object, module);
    let old = state
        .current_locomotor
        .map_or(0.0, |l| state.locomotor_set.locomotors[l].preferred_height);
    let mut new = old;
    let m = machine(list, object, module);
    let (goal_object, goal_position) = (m.goal_object, m.goal_position);
    let bldg = list.find(goal_object).filter(|&b| {
        !list.objects[b].effectively_dead
            && is_kind_of(&ctx.things.templates[list.objects[b].template], "STRUCTURE")
    });
    let dest = match bldg {
        Some(b) => {
            new = max_height_above_position(&list.objects[b].geometry) + d.min_drop_height;
            if new < old {
                new = old;
            }
            list.objects[b].position
        }
        None => goal_position,
    };
    set_preferred_height(list, object, module, new);
    let dest_z = ground_height(ctx.terrain, dest[0], dest[1]) + new;
    let target = list.find(goal_object);
    let adjusts = !target.is_some_and(|_| ai(list, object, module).ignore_obstacle == goal_object);
    let goal = target.map_or(goal_position, |t| list.objects[t].position);
    let mut move_to = new_move_to(list, object, module, goal, adjusts);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    machine(list, object, module).state =
        AiStateId::ChinookMoveToBuilding(Box::new(MoveToBuildingState {
            move_to,
            old_preferred_height: old,
            new_preferred_height: new,
            dest_z,
        }));
    wake_up_now(list, ctx, object, module);
    Ok(())
}

fn set_preferred_height(list: &mut ObjectList, object: usize, module: usize, height: f32) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].preferred_height = height;
    }
}

/// `ChinookMoveToBldgState::update`: the move, which also needs the height
/// right. Arrived, the drop; failed, idle.
pub(super) fn update_move_to_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    update_move_to_goal(list, ctx, object, module);
    let mut status = internal_move_status(list, ctx, object, module)?;
    let AiStateId::ChinookMoveToBuilding(state) = &machine(list, object, module).state else {
        unreachable!("a Chinook moving to drop");
    };
    let dest_z = state.dest_z;
    if status != MoveStatus::Continue && (list.objects[object].position[2] - dest_z).abs() > 3.0 {
        status = MoveStatus::Continue;
    }
    match status {
        MoveStatus::Continue => Ok(()),
        MoveStatus::Arrived => {
            exit_move_to_building(list, object, module);
            enter_combat_drop(list, ctx, object, module)
        }
        MoveStatus::Failed => {
            exit_move_to_building(list, object, module);
            enter_idle(list, ctx, object, module);
            Ok(())
        }
    }
}

/// `ChinookMoveToBldgState::onExit`: its height back, and the move ends.
pub(super) fn exit_move_to_building(list: &mut ObjectList, object: usize, module: usize) {
    let AiStateId::ChinookMoveToBuilding(state) = &machine(list, object, module).state else {
        unreachable!("a Chinook moving to drop");
    };
    let old = state.old_preferred_height;
    set_preferred_height(list, object, module, old);
    super::jet::set_locomotor_flags(list, object, module, 0, ULTRA_ACCURATE);
    super::moving::ending_move(ai_mut(list, object, module));
    machine(list, object, module).state = AiStateId::Idle;
}

/// `ChinookCombatDropState::onEnter`: held, dropping, its boxes gone; a rope
/// for each pair of `RopeStart` and `RopeEnd` bones up to its count, each
/// with its first drop a while off. With no ropes, idle. When the rope
/// template is missing the original still creates the rope record but skips
/// its geometry, leaving those fields uninitialized (undefined behaviour);
/// this port computes the same geometry deterministically, the drawable being
/// the only thing the missing template actually removes.
fn enter_combat_drop(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let d = chinook_data(list, ctx, object, module);
    crate::properties::set_disabled(list, object, DISABLED_HELD, ctx);
    let state = ai_mut(list, object, module);
    state.chinook = Some(ChinookFlightStatus::DoingCombatDrop);
    state.number_boxes = 0;
    let now = ctx.frame;
    let starts = pristine_bone_transforms(list, ctx, object, b"RopeStart", 1, 32)?;
    let ends = pristine_bone_transforms(list, ctx, object, b"RopeEnd", 1, 32)?;
    let count = (d.num_ropes as usize).min(starts.len()).min(ends.len());
    let transform = object_transform(list, object);
    let mut ropes = Vec::with_capacity(count);
    for i in 0..count {
        // `convertBonePosToWorldPos`'s inlined `mul` (ChinookAIUpdate.cpp:523), on the x87.
        let drop_start = Matrix3D::multiply_retail_x87(&transform, &ends[i]);
        let rope_pos = transform.transform_vector(starts[i].translation());
        let layer = highest_healthy_layer_for_destination(list, ctx, rope_pos)?;
        let rope_len_max = rope_pos[2]
            - layer_height(list, ctx, rope_pos[0], rope_pos[1], layer)?
            - d.rope_final_height;
        let delay = ctx
            .random
            .inclusive_i32(d.per_rope_delay_min as i32, d.per_rope_delay_max as i32);
        ropes.push(Rope {
            drop_start,
            rope_speed: 0.0,
            rope_len: 1.0,
            rope_len_max,
            next_drop_time: (now as i32 + delay - d.per_rope_delay_min as i32) as u32,
            rappellers: Vec::new(),
        });
    }
    if ropes.is_empty() {
        machine(list, object, module).state = AiStateId::ChinookCombatDrop(Vec::new());
        exit_combat_drop(list, ctx, object, module)?;
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    machine(list, object, module).state = AiStateId::ChinookCombatDrop(ropes);
    Ok(())
}

fn ropes(list: &mut ObjectList, object: usize, module: usize) -> &mut Vec<Rope> {
    match &mut machine(list, object, module).state {
        AiStateId::ChinookCombatDrop(ropes) => ropes,
        _ => unreachable!("a combat drop"),
    }
}

/// `Thing::isAboveTerrain`, on its own layer.
fn is_above_terrain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<bool> {
    let o = &list.objects[object];
    let [x, y, z] = o.position;
    Ok(z - layer_height(list, ctx, x, y, o.layer)? > 0.0)
}

/// `ChinookCombatDropState::update`: the rappellers down (or dead) are let
/// go; each rope lengthens toward the ground (holding back its drops if it
/// must wait for it), and when its time comes sends the next rappeller out
/// of the door, to its end, down to the target. With every rope clear and no
/// one left to go, idle.
pub(super) fn update_combat_drop(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if list.objects[object].effectively_dead {
        exit_combat_drop(list, ctx, object, module)?;
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    let d = chinook_data(list, ctx, object, module);
    let mut all = std::mem::take(ropes(list, object, module));
    for rope in &mut all {
        let mut kept = Vec::new();
        for &id in &rope.rappellers {
            if let Some(r) = list.find(id) {
                if !list.objects[r].effectively_dead && is_above_terrain(list, ctx, r)? {
                    kept.push(id);
                }
            }
        }
        rope.rappellers = kept;
    }
    let now = ctx.frame;
    let (goal_object, goal_position) = {
        let m = machine(list, object, module);
        (m.goal_object, m.goal_position)
    };
    let mut in_use = 0;
    for rope in &mut all {
        if rope.rope_len < rope.rope_len_max {
            rope.rope_speed =
                (rope.rope_speed + ctx.minefield.gravity.abs()).min(d.rope_drop_speed);
            rope.rope_len += rope.rope_speed;
            if d.wait_for_ropes_to_drop {
                rope.next_drop_time += 1;
                continue;
            }
        }
        if now >= rope.next_drop_time {
            if let Some(rappeller) = potential_rappeller(list, ctx, object) {
                if crate::contain::is_specific_rider_free_to_exit(list, ctx, object, rappeller)? {
                    crate::contain::exit_object_via_door(list, ctx, object, rappeller)?;
                }
                crate::object::set_transform_matrix(list, ctx, rappeller, &rope.drop_start)?;
                if let Some(rai) = crate::pathfind::ai_module(list, rappeller) {
                    ai_mut(list, rappeller, rai).desired_speed = rappel_speed(ctx, d);
                    ai_rappel_into(
                        list,
                        ctx,
                        rappeller,
                        rai,
                        list.find(goal_object),
                        goal_position,
                        CommandSource::Ai,
                    )?;
                }
                rope.rappellers.push(list.objects[rappeller].id);
                rope.next_drop_time = now
                    + ctx
                        .random
                        .inclusive_i32(d.per_rope_delay_min as i32, d.per_rope_delay_max as i32)
                        as u32;
            }
        }
        if !rope.rappellers.is_empty() {
            in_use += 1;
        }
    }
    *ropes(list, object, module) = all;
    if in_use == 0 && potential_rappeller(list, ctx, object).is_none() {
        exit_combat_drop(list, ctx, object, module)?;
        enter_idle(list, ctx, object, module);
    }
    Ok(())
}

/// `ChinookCombatDropState::onExit`: no longer held, flying; if it died, its
/// rappellers on the ropes stop. (The ropes fall away on the client.)
pub(super) fn exit_combat_drop(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    crate::properties::clear_disabled(list, object, DISABLED_HELD, ctx);
    ai_mut(list, object, module).chinook = Some(ChinookFlightStatus::Flying);
    let all = std::mem::take(ropes(list, object, module));
    machine(list, object, module).state = AiStateId::Idle;
    if list.objects[object].effectively_dead {
        for id in all.iter().flat_map(|r| r.rappellers.iter()) {
            if let Some(r) = list.find(*id) {
                if crate::pathfind::ai_module(list, r).is_some() {
                    crate::ai_player::ai_idle_from(list, ctx, r, CommandSource::Ai)?;
                }
            }
        }
    }
    Ok(())
}

/// `aiRappelInto` through `aiDoCommand`, `privateRappelInto` and
/// `AIRappelState::onEnter`: only what can rappel does, roped and still, down
/// to the highest layer below, or onto the roof of a living structure, as
/// fast as it is told up to two and a half seconds' fall.
pub fn ai_rappel_into(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: Option<usize>,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    // `aiRappelInto` goes through `aiDoCommand`, whose gate the dead and a
    // computer player's sleeping units fail (`ea-AIUpdate.cpp:2596-2629`).
    if !allowed_to_respond_to_ai_commands(list, ctx, object, module, source) {
        return Ok(());
    }
    let id = target.map_or(INVALID_ID, |t| list.objects[t].id);
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_object = id;
    m.goal_position = pos;
    m.sleep_till = 0;
    let state = ai_mut(list, object, module);
    state.blocked_frames = 0;
    state.is_blocked = false;
    state.is_blocked_and_stuck = false;
    state.last_command_source = source;
    if !is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "CAN_RAPPEL",
    ) {
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    list.objects[object].module_conditions |= crate::art::condition_bit("RAPPELLING");
    crate::physics::reset_dynamic_physics(list, ctx, object)?;
    let bldg = target.filter(|&b| {
        !list.objects[b].effectively_dead
            && is_kind_of(&ctx.things.templates[list.objects[b].template], "STRUCTURE")
    });
    let at = list.objects[object].position;
    let layer = highest_healthy_layer_for_destination(list, ctx, at)?;
    let mut dest_z = layer_height(list, ctx, at[0], at[1], layer)?;
    match bldg {
        Some(b) => dest_z += max_height_above_position(&list.objects[b].geometry),
        None => set_layer(list, ctx, object, layer)?,
    }
    let max_rate = ctx.minefield.gravity.abs() * LOGICFRAMES_PER_SECOND * 2.5;
    let rate = -ai(list, object, module).desired_speed.min(max_rate);
    machine(list, object, module).state = AiStateId::Rappel(RappelState {
        rappel_rate: rate,
        dest_z,
        target_is_bldg: bldg.is_some(),
    });
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `PhysicsBehavior::scrubVelocityZ`.
fn scrub_velocity_z(physics: &mut crate::physics::Physics, desired: f32) {
    if desired.abs() < 0.001 {
        physics.vel[2] = 0.0;
    } else if (desired < 0.0 && physics.vel[2] < desired)
        || (desired > 0.0 && physics.vel[2] > desired)
    {
        physics.vel[2] = desired;
    }
    physics.vel_mag = crate::physics::INVALID_VEL_MAG;
}

/// `AIRappelState::update`: held to the rope's speed, down to the roof (or
/// the ground, should the building go). There it clears out and enters the
/// building, or is set beside it, or stands on the ground; then idle, unless
/// the fallback has already replaced the state with a path.
pub(super) fn update_rappel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::Rappel(mut state) = machine(list, object, module).state.clone() else {
        unreachable!("a rappel");
    };
    let pos = list.objects[object].position;
    let goal = machine(list, object, module).goal_object;
    let bldg = list
        .find(goal)
        .filter(|&b| !list.objects[b].effectively_dead);
    if state.target_is_bldg && bldg.is_none() {
        state.target_is_bldg = false;
        state.dest_z = ground_height(ctx.terrain, pos[0], pos[1]);
    }
    if let Some(p) = physics_module(list, ctx, object) {
        if let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state {
            super::locomotion::scrub_velocity_2d(physics, 0.0);
            scrub_velocity_z(physics, state.rappel_rate);
        }
    }
    if !state.target_is_bldg {
        state.dest_z = layer_height(list, ctx, pos[0], pos[1], list.objects[object].layer)?;
    }
    machine(list, object, module).state = AiStateId::Rappel(state);
    if pos[2] > state.dest_z {
        return Ok(());
    }
    crate::object::set_position(list, ctx, object, [pos[0], pos[1], state.dest_z])?;
    if let Some(bldg) = bldg.filter(|_| state.target_is_bldg) {
        land_on_building(list, ctx, object, module, bldg)?;
    }
    // `result = STATE_SUCCESS`, unless the state changed during `update()`:
    // a fallback that got a path has already had the rappel's `onExit` and
    // entered the path, so `updateStateMachine` discards the success and
    // never enters idle. Valid entry, a kill and a pathless fallback do
    // transition, so only they draw idle's initial sleep offset.
    if matches!(machine(list, object, module).state, AiStateId::Rappel(_)) {
        exit_rappel(list, object, module);
        enter_idle(list, ctx, object, module);
    }
    Ok(())
}

/// The end of `AIRappelState::update` on a roof: `killEnemiesInContainer`
/// for up to two; with two, it dies too; otherwise in, or beside it and down
/// the nearest clear path from there. The path replaces the state inside the
/// update, so its `onExit` runs there and the outer success is discarded.
fn land_on_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    bldg: usize,
) -> io::Result<()> {
    const MAX_TO_KILL: usize = 2;
    let mut killed = 0;
    while killed < MAX_TO_KILL {
        let enemy = crate::ai::group::rider_list(list, ctx, bldg)
            .into_iter()
            .find(|&e| {
                !list.objects[e].effectively_dead
                    && crate::contain::relationship(list, ctx, object, e)
                        == crate::player::Relationship::Enemies
            });
        let Some(enemy) = enemy else {
            break;
        };
        if let Some(container) = list.objects[enemy].contained_by {
            crate::contain::remove_from_contain(list, ctx, container, enemy)?;
        }
        crate::death::score_the_kill(list, ctx, object, enemy)?;
        crate::death::kill(list, ctx, enemy)?;
        killed += 1;
    }
    if killed == MAX_TO_KILL {
        return crate::death::kill(list, ctx, object);
    }
    if crate::contain::is_valid_for_entering(list, ctx, bldg, object, true)? {
        return crate::contain::add_entering(list, ctx, bldg, object);
    }
    // A full (or nearly full) building: put the rappeller on the ground
    // beside it and path it clear, rather than leave it on the roof with a
    // rope that can never clear.
    let exit_angle = list.objects[bldg].orientation;
    let offset = bounding_circle_radius(&list.objects[object].geometry)
        .min(bounding_circle_radius(&list.objects[bldg].geometry));
    let angle = ctx
        .random
        .real_f32(std::f32::consts::PI, 2.0 * std::f32::consts::PI);
    let bldg_pos = list.objects[bldg].position;
    let x = bldg_pos[0]
        + iron_dunes_core::fast_math::x87_mul_ext(
            offset,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
        );
    let y = bldg_pos[1]
        + iron_dunes_core::fast_math::x87_mul_ext(
            offset,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
        );
    let start = [x, y, ground_height(ctx.terrain, x, y)];
    crate::object::set_position(list, ctx, object, start)?;
    crate::object::set_orientation(list, ctx, object, exit_angle)?;
    if let Some(end) = crate::build_assistant::find_position_around_from_angle(
        list,
        ctx,
        start,
        200.0,
        1.5 * std::f32::consts::PI,
    )? {
        super::moving::ai_follow_path(
            list,
            ctx,
            object,
            module,
            vec![end],
            list.objects[bldg].id,
            CommandSource::Ai,
            false,
        )?;
    }
    Ok(())
}

/// `AIRappelState::onExit`.
pub(super) fn exit_rappel(list: &mut ObjectList, object: usize, module: usize) {
    list.objects[object].module_conditions &= !crate::art::condition_bit("RAPPELLING");
    ai_mut(list, object, module).desired_speed = FAST_AS_POSSIBLE;
    machine(list, object, module).state = AiStateId::Idle;
}
