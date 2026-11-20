// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIUpdateInterface::doLocomotor` and the distance to the goal, the
//! point on the path, and the bridge layer a unit is on (AIUpdate.cpp,
//! AIPathfind.cpp, TerrainLogic.cpp).

use super::*;

/// `AIUpdateInterface::doLocomotor` with a goal on the path: a unit
/// with no path yet sleeps while it waits for one. On the ground, the
/// locomotor heads for the point `computePointOnPath` gives, at the
/// desired speed within the locomotor's top speed for the body's damage;
/// a blocked unit slows to its blocked speed and then by 5% a frame, and
/// one no longer blocked picks up by 5% a frame from at least a fifth of
/// its speed, never above that limit. The locomotor moves toward the
/// point ([`crate::ai::locomotion::move_towards_position`]); a unit no longer
/// blocked counts one blocked frame at most, and the object is an
/// airborne target above the locomotor's targeting height. In the air,
/// the goal and distance are the flight's, past any obstacles.
pub(crate) fn locomotor_on_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    mut blocked: bool,
) -> io::Result<u32> {
    let state = ai(list, object, module);
    if state.path.is_none() {
        if state.waiting_for_path {
            return Ok(UPDATE_SLEEP_FOREVER);
        }
        return Err(unsupported("a locomotor's goal on a path it does not have"));
    }
    let (goal, dist) = if is_doing_ground_movement(list, ctx, object, state)? {
        with_crc_debug(|debug| {
            if let Some(debug) = debug {
                debug.log(format!(
                    "AIUpdateInterface::doLocomotor() - calling computePointOnPath() for {}",
                    debug_describe_object(list, ctx, object)
                ));
            }
        });
        let info = point_on_path(list, ctx, object, module)?;
        // A possible bridge in the path.
        update_layer(list, ctx, object, info.layer)?;
        (info.pos_on_path, info.dist_along_path)
    } else {
        let pos = list.objects[object].position;
        let path = ai_mut(list, object, module).path.as_mut().expect("a path");
        path.compute_flight_dist_to_goal(pos)
    };
    let damage = list.objects[object]
        .body
        .and_then(|b| match &list.objects[object].modules[b].state {
            ModuleState::ActiveBody(body) => Some(body.damage_state),
            _ => None,
        })
        .unwrap_or(0);
    let state = ai_mut(list, object, module);
    let locomotor = &state.locomotor_set.locomotors[current];
    let template = &ctx.locomotors.templates[&locomotor.template];
    // getMaxSpeedForCondition (IS_CONDITION_BETTER).
    let mut max_speed = if damage < ctx.minefield.movement_penalty_damage_state {
        template.max_speed
    } else {
        template.max_speed_damaged
    };
    if max_speed > locomotor.max_speed {
        max_speed = locomotor.max_speed;
    }
    let mut speed = state.desired_speed;
    if speed == FAST_AS_POSSIBLE || speed > max_speed {
        speed = max_speed;
    }
    if blocked && speed > state.cur_max_blocked_speed {
        speed = state.cur_max_blocked_speed;
        if state.bump_speed_limit > speed {
            state.bump_speed_limit = speed;
        }
        state.bump_speed_limit *= 0.95;
        speed = state.bump_speed_limit;
    } else {
        blocked = false;
        if state.bump_speed_limit < FAST_AS_POSSIBLE {
            if state.bump_speed_limit < speed * 0.2 {
                state.bump_speed_limit = speed * 0.2;
            }
            state.bump_speed_limit *= 1.05;
        }
        if speed > state.bump_speed_limit {
            speed = state.bump_speed_limit;
        }
    }
    let on_path_dist = dist + state.path_extra_distance;
    crate::ai::locomotion::move_towards_position(
        list,
        ctx,
        object,
        module,
        current,
        goal,
        on_path_dist,
        speed,
        &mut blocked,
    )?;
    finish_locomotor(list, ctx, object, module, current, blocked)
}

/// `AIUpdateInterface::doLocomotor` with an explicit goal: toward it, at the
/// desired speed within the locomotor's top speed for the body's damage.
pub(crate) fn locomotor_explicit(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    goal: [f32; 3],
    mut blocked: bool,
) -> io::Result<u32> {
    let max = crate::ai::locomotion::current_locomotor_speed(list, ctx, object, module);
    let mut speed = ai(list, object, module).desired_speed;
    if speed == FAST_AS_POSSIBLE || speed > max {
        speed = max;
    }
    crate::ai::locomotion::move_towards_position(
        list,
        ctx,
        object,
        module,
        current,
        goal,
        0.0,
        speed,
        &mut blocked,
    )?;
    finish_locomotor(list, ctx, object, module, current, blocked)
}

/// `AIUpdateInterface::doLocomotor` with an angle for a goal.
pub(crate) fn locomotor_angle(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    angle: f32,
    blocked: bool,
) -> io::Result<u32> {
    crate::ai::locomotion::move_towards_angle(list, ctx, object, module, current, angle)?;
    finish_locomotor(list, ctx, object, module, current, blocked)
}

/// The end of `AIUpdateInterface::doLocomotor` with a goal: a unit no longer
/// blocked counts one blocked frame at most, and the object is an airborne
/// target above its locomotor's height.
pub(super) fn finish_locomotor(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    blocked: bool,
) -> io::Result<u32> {
    let state = ai_mut(list, object, module);
    if !blocked && state.blocked_frames > 1 {
        state.blocked_frames = 1;
    }
    state.cur_max_blocked_speed = FAST_AS_POSSIBLE;
    let locomotor = &state.locomotor_set.locomotors[current];
    let airborne_targeting_height =
        ctx.locomotors.templates[&locomotor.template].airborne_targeting_height;
    // `getHeightAboveTerrain()` caches the height until the object moves
    // again; a missile's `setLayer` after its update keeps it, so its
    // physics still measures from the old layer (reference/ea-AIUpdate.cpp:
    // 2299-2303, ea-MissileAIUpdate.cpp:742-746; g6-airforce-6ffa: missile
    // 2643 crossing onto a bridge at 8500).
    let height = crate::ai::height_above_terrain(list, ctx, object)?;
    let o = &mut list.objects[object];
    if height > airborne_targeting_height as f32 {
        o.status |= OBJECT_STATUS_AIRBORNE_TARGET;
    } else {
        o.status &= !OBJECT_STATUS_AIRBORNE_TARGET;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `isSamePosition`: the goal moved by no more than a tenth of the
/// distance from the unit to it, in 2D.
pub(in crate::ai) fn is_same_position(ours: [f32; 3], prev: [f32; 3], cur: [f32; 3]) -> bool {
    let diff = [cur[0] - prev[0], cur[1] - prev[1]];
    let to_target = [cur[0] - ours[0], cur[1] - ours[1]];
    let tolerance_sqr =
        (to_target[0] * to_target[0] + to_target[1] * to_target[1]) * (1.0 / (10.0 * 10.0));
    diff[0] * diff[0] + diff[1] * diff[1] <= tolerance_sqr
}

/// `AIUpdateInterface::getLocomotorDistanceToGoal`: none without a goal
/// on a path or a locomotor; on the ground, the distance along the path
/// past its closest point, or the straight distance to the path's end
/// when that is longer or the path's distance is under a cell. A
/// locomotor measuring in 3D and a missile measure straight to the
/// path's end in 3D. An aircraft, a hovercraft and a unit with extra
/// distance to go take the flight's distance, no more than the straight
/// distance in 2D.
pub(crate) fn locomotor_distance_to_goal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<f32> {
    let state = ai(list, object, module);
    if state.locomotor_goal != LocomotorGoalType::PositionOnPath || state.path.is_none() {
        return Ok(0.0);
    }
    let Some(current) = state.current_locomotor else {
        return Ok(0.0);
    };
    let locomotor = &state.locomotor_set.locomotors[current];
    let thing = &ctx.things.templates[list.objects[object].template];
    if locomotor.flags & IS_CLOSE_ENOUGH_DIST_3D != 0 || kind_of!(thing, "PROJECTILE") {
        let path = state.path.as_ref().expect("a path");
        let goal = path.nodes[path.last().expect("a node")].position;
        let pos = list.objects[object].position;
        let d = [0, 1, 2].map(|i| goal[i] - pos[i]);
        return Ok((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
    }
    let hover = ctx
        .locomotors
        .templates
        .get(&locomotor.template)
        .is_some_and(|t| APPEARANCE_NAMES[t.appearance] == "HOVER");
    // `JetAIUpdate::getTreatAsAircraftForLocoDistToGoal`: a taxiing jet
    // never measures as an aircraft does.
    let taxiing = state.jet.as_ref().is_some_and(|jet| jet.taxi_in_progress);
    let treat_as_aircraft = !is_doing_ground_movement(list, ctx, object, state)?
        || state.path_extra_distance > PATHFIND_CLOSE_ENOUGH
        || hover;
    if treat_as_aircraft && !taxiing {
        let pos = list.objects[object].position;
        let path = ai_mut(list, object, module).path.as_mut().expect("a path");
        let (_, dist) = path.compute_flight_dist_to_goal(pos);
        let goal = path.nodes[path.last().expect("a node")].position;
        let (dx, dy) = (goal[0] - pos[0], goal[1] - pos[1]);
        let dist_sqr = dx * dx + dy * dy;
        return Ok(if dist * dist > dist_sqr {
            dist_sqr.sqrt()
        } else {
            dist
        });
    }
    with_crc_debug(|debug| {
        if let Some(debug) = debug {
            debug.log(format!(
                "AIUpdateInterface::getLocomotorDistanceToGoal() - calling computePointOnPath() for object {}",
                list.objects[object].id
            ));
        }
    });
    let info = point_on_path(list, ctx, object, module)?;
    let path = ai(list, object, module).path.as_ref().expect("a path");
    let goal = path.nodes[path.last().expect("a node")].position;
    let pos = list.objects[object].position;
    let (dx, dy) = (goal[0] - pos[0], goal[1] - pos[1]);
    let dist_sqr = dx * dx + dy * dy;
    let dist = info.dist_along_path;
    Ok(if dist < PATHFIND_CELL_SIZE_F || dist * dist < dist_sqr {
        dist_sqr.sqrt()
    } else {
        dist
    })
}

/// `Path::computePointOnPath` for the unit's path from where it stands.
pub(crate) fn point_on_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<PointOnPath> {
    let mut path = ai_mut(list, object, module).path.take().expect("a path");
    let surfaces = ai(list, object, module).locomotor_set.valid_surfaces;
    let pos = list.objects[object].position;
    let info = compute_point_on_path(list, ctx, object, surfaces, &mut path, pos);
    ai_mut(list, object, module).path = Some(path);
    info
}

/// `Pathfinder::updateLayer`: a unit that does not touch the bridge it
/// heads for stays on the ground.
pub(crate) fn update_layer(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    mut layer: u8,
) -> io::Result<()> {
    if layer != LAYER_GROUND && !object_interacts_with_bridge_layer(list, object, layer, true)? {
        layer = LAYER_GROUND;
    }
    crate::object::set_layer(list, ctx, object, layer)
}

/// `TerrainLogic::objectInteractsWithBridgeLayer`: a unit on a wall, or
/// over one, touches it; a unit over a bridge or at its ends touches it
/// when near its height, and (if asked) the bridge is not rubble.
pub(crate) fn object_interacts_with_bridge_layer(
    list: &ObjectList,
    object: usize,
    layer: u8,
    consider_bridge_health: bool,
) -> io::Result<bool> {
    let o = &list.objects[object];
    let [x, y, z] = o.position;
    if layer == LAYER_GROUND {
        return Ok(false);
    }
    if layer == LAYER_WALL {
        return Ok(o.layer == LAYER_WALL || list.pathfinder.is_point_on_wall(x, y));
    }
    let Some(bridge) = list.bridges.iter().rev().find(|b| b.layer == layer) else {
        return Ok(false);
    };
    let radius = o.geometry.minor_radius + crate::pathfind::PATHFIND_CELL_SIZE_F / 2.0;
    let bounds = [[x - radius, y - radius], [x + radius, y + radius]];
    if !bridge.is_point_on_bridge(x, y) && !bridge.is_cell_on_end(bounds) {
        return Ok(false);
    }
    let delta = (z - bridge.bridge_height(x, y)?).abs();
    Ok(delta <= crate::pathfind::layer::LAYER_Z_CLOSE_ENOUGH_F
        && (!consider_bridge_health || bridge.cur_damage_state != crate::body::BODY_RUBBLE))
}
