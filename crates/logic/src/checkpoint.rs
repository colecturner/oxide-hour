// Based on EA's CheckpointUpdate.cpp and PilotFindVehicleUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Two small updates that look around: the gates that open for allies
//! and shut for enemies, and the computer players' pilots.
use crate::ai;
use crate::body;
use crate::game_logic::is_kind_of;
use crate::module::{CommandSource, ModuleState};
use crate::object::{NewObjectContext, ObjectList};
use crate::partition;
use crate::player::PlayerType;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::controlling_player;
use iron_dunes_data::module::PilotFindVehicleUpdateModuleData;
use std::io;

/// How far a gate's minor radius moves each frame.
const GATE_STEP: f32 = 0.333;

/// `setMinorRadius` with `setGeometryInfo`: the object registers again
/// with the partition manager, for its size.
fn set_minor_radius(list: &mut ObjectList, object: usize, radius: f32) {
    list.objects[object].geometry.minor_radius = radius;
    partition::unregister_object(list, object);
    partition::register_object(list, object);
}

/// `CheckpointUpdate::update`, every frame: at its full width, it looks
/// for enemies and allies within its vision, then opens (narrowing) with
/// only allies near and closes otherwise. The scan delay is unused in the
/// original, which always scans. The width only moves with a drawable,
/// which the stock gates have.
pub fn update(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let ModuleState::Checkpoint {
        max_minor_radius, ..
    } = list.objects[object].modules[module].state
    else {
        unreachable!("a CheckpointUpdate");
    };
    let radius = list.objects[object].geometry.minor_radius;
    let range = list.objects[object].vision_range;
    set_minor_radius(list, object, max_minor_radius);
    let enemy = ai::find_closest_enemy(list, ctx, object, range)?.is_some();
    let ally = ai::find_closest_ally(list, ctx, object, range)?.is_some();
    set_minor_radius(list, object, radius);
    let ModuleState::Checkpoint {
        ally_near,
        enemy_near,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a CheckpointUpdate");
    };
    (*ally_near, *enemy_near) = (ally, enemy);
    let open = !enemy && ally;
    let new_radius = if open && radius > 0.0 {
        radius - GATE_STEP
    } else if !open && radius < max_minor_radius {
        radius + GATE_STEP
    } else {
        radius
    };
    set_minor_radius(list, object, new_radius);
    Ok(UPDATE_SLEEP_NONE)
}

/// `PilotFindVehicleUpdate::update`: only for players not human, and only
/// with an AI, which idle looks for one of its player's vehicles healthy
/// enough to enter, and otherwise goes once to its base's center.
pub fn update_pilot(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PilotFindVehicleUpdateModuleData,
) -> io::Result<u32> {
    let player = controlling_player(list, ctx, object);
    if ctx.players.players[player].player_type == PlayerType::Human {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let Some(ai_at) = crate::pathfind::ai_module(list, object) else {
        return Ok(UPDATE_SLEEP_FOREVER);
    };
    let ModuleState::Ai(state) = &list.objects[object].modules[ai_at].state else {
        unreachable!("an AI module");
    };
    if !state.is_idle() {
        return Ok(data.scan_frames);
    }
    // scanClosestTarget, near to far: healthy enough, and one it would enter.
    let off_map = list.objects[object].off_map;
    let vehicles = partition::objects_near_to_far_by_center(
        list,
        list.objects[object].position,
        data.scan_range,
        |o| {
            let them = &list.objects[o];
            Ok(is_kind_of(&ctx.things.templates[them.template], "VEHICLE")
                && !them.effectively_dead
                && controlling_player(list, ctx, o) == player
                && them.off_map == off_map
                && them.body.is_some()
                && body::health(them) >= body::max_health(them) * data.min_health)
        },
    )?;
    let vehicle = vehicles
        .into_iter()
        .find(|&o| crate::collide::would_like_to_collide_with(list, ctx, object, o));
    if let Some(vehicle) = vehicle {
        ai::moving::ai_enter(list, ctx, object, ai_at, vehicle, CommandSource::Ai)?;
        let ModuleState::PilotFindVehicle { did_move_to_base } =
            &mut list.objects[object].modules[module].state
        else {
            unreachable!("a PilotFindVehicleUpdate");
        };
        *did_move_to_base = false;
        return Ok(data.scan_frames);
    }
    let ModuleState::PilotFindVehicle { did_move_to_base } =
        list.objects[object].modules[module].state
    else {
        unreachable!("a PilotFindVehicleUpdate");
    };
    let center = crate::ai_player::base_center(ctx, player);
    if let (false, Some([x, y])) = (did_move_to_base, center) {
        ai::moving::ai_move_to_position(list, ctx, object, ai_at, [x, y, 0.0], CommandSource::Ai)?;
        let ModuleState::PilotFindVehicle { did_move_to_base } =
            &mut list.objects[object].modules[module].state
        else {
            unreachable!("a PilotFindVehicleUpdate");
        };
        *did_move_to_base = true;
    }
    Ok(data.scan_frames)
}
