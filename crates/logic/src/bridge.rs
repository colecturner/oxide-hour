// Based on EA's BridgeBehavior.cpp, BridgeTowerBehavior.cpp and
// TerrainLogic.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `BridgeBehavior` and `BridgeTowerBehavior`: a bridge and its towers share
//! the same fraction of damage and healing, and die together; a bridge made
//! rubble takes its pathfinding layer and what stands on it, and throws off
//! its effects. Sounds and the radar's refresh are the client's. The
//! scaffolding a dozer's repair raises is not modelled because retail 1.04
//! cannot raise it: `ActionManager::canRepairObject` rejects `KINDOF_BRIDGE`
//! and `KINDOF_BRIDGE_TOWER` (bridge repair was cut on 12/12/02), so no
//! repair task ever reaches `BridgeBehavior::createScaffolding`.

use crate::body::{DamageInfo, BODY_RUBBLE};
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList, LAYER_GROUND};
use crate::update::UPDATE_SLEEP_NONE;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::BridgeBehaviorModuleData;
use iron_dunes_data::roads::TerrainRoadType;
use std::io;

/// `getBridgeBehaviorInterfaceFromObject`'s `getTowerID`s.
fn towers_of(list: &ObjectList, bridge: usize) -> [crate::object::ObjectId; 4] {
    list.objects[bridge]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Bridge { towers, .. } => Some(towers),
            _ => None,
        })
        .unwrap_or([crate::object::INVALID_ID; 4])
}

/// `BridgeTowerBehavior::getBridgeID`.
fn bridge_of_tower(list: &ObjectList, tower: usize) -> Option<usize> {
    list.objects[tower]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::BridgeTower { bridge, .. } => list.find(bridge),
            _ => None,
        })
}

fn source_is(list: &ObjectList, ctx: &NewObjectContext<'_>, source: usize, kind: &str) -> bool {
    is_kind_of(&ctx.things.templates[list.objects[source].template], kind)
}

fn damage_share(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    source: usize,
    fraction: f32,
    info: &DamageInfo,
) -> io::Result<()> {
    let share = DamageInfo {
        damage_type: info.damage_type,
        death_type: info.death_type,
        source: Some(source),
        amount: fraction * crate::body::max_health(&list.objects[object]),
        kill: false,
        status_type: 0,
    };
    crate::body::attempt_damage(list, ctx, object, &share)
}

/// `BridgeBehavior::onDamage`: unless a tower passed it on, the towers each
/// take the same fraction of their own health, from the bridge.
pub(crate) fn on_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
) -> io::Result<()> {
    let fraction = info.amount / crate::body::max_health(&list.objects[object]);
    if info
        .source
        .is_none_or(|s| !source_is(list, ctx, s, "BRIDGE_TOWER"))
    {
        for id in towers_of(list, object) {
            if let Some(tower) = list.find(id) {
                damage_share(list, ctx, tower, object, fraction, info)?;
            }
        }
    }
    Ok(())
}

/// `BridgeTowerBehavior::onDamage`: unless the bridge or a tower passed it
/// on, the other towers and the bridge each take the same fraction of their
/// own health, from this tower. Damaging the bridge from a tower keeps it
/// from passing the damage on again.
pub(crate) fn tower_on_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
) -> io::Result<()> {
    let Some(bridge) = bridge_of_tower(list, object) else {
        return Ok(());
    };
    let fraction = info.amount / crate::body::max_health(&list.objects[object]);
    if info.source.is_none_or(|s| {
        !source_is(list, ctx, s, "BRIDGE") && !source_is(list, ctx, s, "BRIDGE_TOWER")
    }) {
        for id in towers_of(list, bridge) {
            if let Some(tower) = list.find(id).filter(|&t| t != object) {
                damage_share(list, ctx, tower, object, fraction, info)?;
            }
        }
        damage_share(list, ctx, bridge, object, fraction, info)?;
    }
    Ok(())
}

/// `BridgeBehavior::onHealing`: as its damage.
pub(crate) fn on_healing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    amount: f32,
    source: Option<usize>,
) -> io::Result<()> {
    let fraction = amount / crate::body::max_health(&list.objects[object]);
    if source.is_none_or(|s| !source_is(list, ctx, s, "BRIDGE_TOWER")) {
        for id in towers_of(list, object) {
            if let Some(tower) = list.find(id) {
                let share = fraction * crate::body::max_health(&list.objects[tower]);
                crate::body::attempt_healing(list, ctx, tower, share, Some(object))?;
            }
        }
    }
    Ok(())
}

/// `BridgeTowerBehavior::onHealing`: as its damage.
pub(crate) fn tower_on_healing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    amount: f32,
    source: Option<usize>,
) -> io::Result<()> {
    let Some(bridge) = bridge_of_tower(list, object) else {
        return Ok(());
    };
    let fraction = amount / crate::body::max_health(&list.objects[object]);
    if source.is_none_or(|s| {
        !source_is(list, ctx, s, "BRIDGE") && !source_is(list, ctx, s, "BRIDGE_TOWER")
    }) {
        for id in towers_of(list, bridge) {
            if let Some(tower) = list.find(id).filter(|&t| t != object) {
                let share = fraction * crate::body::max_health(&list.objects[tower]);
                crate::body::attempt_healing(list, ctx, tower, share, Some(object))?;
            }
        }
        let share = fraction * crate::body::max_health(&list.objects[bridge]);
        crate::body::attempt_healing(list, ctx, bridge, share, Some(object))?;
    }
    Ok(())
}

/// `TerrainLogic::deleteBridge`: the pathfinder's layer for the bridge is
/// destroyed, the bridge's object (if any) is destroyed, and the bridge
/// leaves the terrain logic's list. `at` is its index in the list.
pub(crate) fn delete_bridge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    at: usize,
) -> io::Result<()> {
    let object = list.bridges[at].object;
    change_bridge_state(list, ctx, at, false)?;
    if let Some(object) = object.and_then(|id| list.find(id)) {
        crate::destroy::destroy_object(list, ctx, object)?;
    }
    list.pathfinder.remove_bridge(at);
    list.bridges.remove(at);
    Ok(())
}

/// `TerrainLogic::findBridgeAt`: from the list's head, the newest bridge.
pub(crate) fn find_bridge_at(list: &ObjectList, pos: [f32; 3]) -> Option<usize> {
    (0..list.bridges.len())
        .rev()
        .find(|&b| list.bridges[b].is_point_on_bridge(pos[0], pos[1]))
}

/// `getRandomSurfacePosition`: a spot on the bridge, in a cube above it.
fn random_surface_position(
    ctx: &mut NewObjectContext<'_>,
    list: &ObjectList,
    bridge: usize,
    height: f32,
) -> [f32; 3] {
    let info = &list.bridges[bridge].info;
    let along = ctx.random.real_f32(0.0, 1.0);
    let v1 = [0, 1, 2].map(|i| (info.to_left[i] - info.from_left[i]) * along);
    let across = ctx.random.real_f32(0.0, 1.0);
    let v2 = [0, 1, 2].map(|i| (info.from_right[i] - info.from_left[i]) * across);
    let mut pos = [0, 1, 2].map(|i| v1[i] + v2[i] + info.from_left[i]);
    pos[2] += ctx.random.real_f32(0.0, height);
    pos
}

/// `FXListStore::findFXList` found a list for the name.
fn has_fx(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> bool {
    !name.eq_ignore_ascii_case(b"None")
        && ctx
            .fx_lists
            .lists
            .contains_key(&ctx.name_keys.name_to_key(name))
}

/// `doAreaEffects`, for an effect number's list and creation list: each of
/// `NumFXPerType` turns picks a spot for each that exists. The effect itself
/// is the client's, its spot the logic's.
fn do_area_effects(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    bridge: usize,
    road: &TerrainRoadType,
    ocl_name: &[u8],
    fx_name: &[u8],
) -> io::Result<()> {
    let fx = has_fx(ctx, fx_name);
    let ocl = if ocl_name.eq_ignore_ascii_case(b"None") {
        None
    } else {
        Some(ctx.name_keys.name_to_key(ocl_name)).filter(|k| ctx.ocls.lists.contains_key(k))
    };
    if !fx && ocl.is_none() {
        return Ok(());
    }
    for _ in 0..road.num_fx_per_type {
        if fx {
            random_surface_position(ctx, list, bridge, road.transition_effects_height);
        }
        if ocl.is_some() {
            let pos = random_surface_position(ctx, list, bridge, road.transition_effects_height);
            crate::ocl::create_at(list, ctx, ocl, object, pos, None, None)?;
        }
    }
    Ok(())
}

/// `BridgeBehavior::onBodyDamageStateChange`: no longer rubble, it is no
/// longer dead; on the bridge it stands for, with a template, the effects of
/// the change go off, and the terrain logic looks at its bridges.
pub(crate) fn on_body_damage_state_change(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    old_state: usize,
    new_state: usize,
) -> io::Result<()> {
    if new_state != usize::from(BODY_RUBBLE) {
        if let ModuleState::Bridge { death_frame, .. } =
            &mut list.objects[object].modules[module].state
        {
            *death_frame = 0;
        }
    }
    let Some(bridge) = find_bridge_at(list, list.objects[object].position) else {
        return Ok(());
    };
    let roads = ctx.terrain.and_then(|t| t.roads);
    let Some(road) = roads.and_then(|r| r.find_bridge(&list.bridges[bridge].template)) else {
        return Ok(());
    };
    let (ocls, fxs) = if old_state > new_state {
        (&road.repaired_to_ocl, &road.repaired_to_fx)
    } else {
        (&road.damage_to_ocl, &road.damage_to_fx)
    };
    for (ocl, fx) in ocls[new_state].iter().zip(&fxs[new_state]) {
        do_area_effects(list, ctx, object, bridge, road, ocl, fx)?;
    }
    update_bridge_damage_states(list, ctx)
}

/// `TerrainLogic::updateBridgeDamageStates`.
pub(crate) fn update_bridge_damage_states(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    for at in (0..list.bridges.len()).rev() {
        update_damage_state(list, ctx, at)?;
    }
    list.bridge_damage_states_changed = true;
    Ok(())
}

/// `Bridge::updateDamageState`: the bridge takes its object's damage state.
/// Made rubble, its layer is destroyed and everything that was on it, at any
/// height, dies of the fall. No longer rubble, the layer returns.
fn update_damage_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    at: usize,
) -> io::Result<()> {
    list.bridges[at].damage_state_changed = false;
    let Some(id) = list.bridges[at].object else {
        return Ok(());
    };
    let Some(object) = list.find(id) else {
        list.bridges[at].object = None;
        return Ok(());
    };
    let state = crate::body::damage_state(list, object);
    let current = list.bridges[at].cur_damage_state;
    if state == current {
        return Ok(());
    }
    list.bridges[at].cur_damage_state = state;
    let layer = list.bridges[at].layer;
    if state == BODY_RUBBLE {
        change_bridge_state(list, ctx, at, false)?;
        list.bridges[at].damage_state_changed = true;
        for other in (0..list.objects.len()).rev() {
            if list.objects[other].layer == layer
                && crate::ai::moving::object_interacts_with_bridge_layer(list, other, layer, false)?
            {
                let info = DamageInfo {
                    damage_type: DAMAGE_TYPE_NAMES
                        .iter()
                        .position(|n| *n == "FALLING")
                        .expect("a damage type"),
                    death_type: DEATH_NAMES
                        .iter()
                        .position(|n| *n == "SPLATTED")
                        .expect("a death type"),
                    source: Some(other),
                    amount: crate::collide::HUGE_DAMAGE_AMOUNT,
                    kill: false,
                    status_type: 0,
                };
                crate::body::attempt_damage(list, ctx, other, &info)?;
            }
        }
    }
    if current == BODY_RUBBLE {
        // The original re-enables the layer only when no scaffolding is up.
        // `canRepairObject` rejects bridge targets, so none ever is.
        change_bridge_state(list, ctx, at, true)?;
        list.bridges[at].damage_state_changed = true;
    }
    Ok(())
}

/// `Pathfinder::changeBridgeState`.
pub(crate) fn change_bridge_state(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    at: usize,
    repaired: bool,
) -> io::Result<()> {
    let layer = list.bridges[at].layer;
    let Some(terrain) = ctx.terrain else {
        return Ok(());
    };
    list.pathfinder
        .change_bridge_state(layer, repaired, &list.bridges, terrain, ctx.frame)
}

/// `TerrainLogic::isBridgeBroken` (the state just changed, to rubble) and,
/// not broken, `isBridgeRepaired` (just changed, from it).
pub(crate) fn bridge_just_changed(list: &ObjectList, object: usize, to_rubble: bool) -> bool {
    let id = list.objects[object].id;
    list.bridges
        .iter()
        .rev()
        .find(|b| b.object == Some(id))
        .is_some_and(|b| b.damage_state_changed && (b.cur_damage_state == BODY_RUBBLE) == to_rubble)
}

/// `BridgeBehavior::onDie`: its towers die, what was on it falls, and the
/// timed effects begin.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    for id in towers_of(list, object) {
        if let Some(tower) = list.find(id) {
            crate::death::kill(list, ctx, tower)?;
        }
    }
    handle_objects_on_bridge_on_die(list, ctx, object)?;
    let frame = ctx.frame;
    if let ModuleState::Bridge { death_frame, .. } = &mut list.objects[object].modules[module].state
    {
        *death_frame = frame;
    }
    Ok(())
}

/// `BridgeTowerBehavior::onDie`: the bridge dies, which kills the towers.
pub(crate) fn tower_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    match bridge_of_tower(list, object) {
        Some(bridge) => crate::death::kill(list, ctx, bridge),
        None => Ok(()),
    }
}

/// `Line2D`'s `IntersectLine2D`.
fn intersect_line_2d(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    let denom = (b[0] - a[0]) * (d[1] - c[1]) - (b[1] - a[1]) * (d[0] - c[0]);
    if denom == 0.0 {
        return false;
    }
    let r = ((a[1] - c[1]) * (d[0] - c[0]) - (a[0] - c[0]) * (d[1] - c[1])) / denom;
    let s = ((a[1] - c[1]) * (b[0] - a[0]) - (a[0] - c[0]) * (b[1] - a[1])) / denom;
    (0.0..=1.0).contains(&r) && (0.0..=1.0).contains(&s)
}

/// `Line2D`'s `PointInsideArea2D`: even-odd winding, toward a far point.
fn point_inside_area_2d(pos: [f32; 3], area: &[[f32; 3]; 4]) -> bool {
    const REALLY_FAR_POINT: [f32; 2] = [1_000_000.0, 1_000_000.0];
    let point = [pos[0], pos[1]];
    let crossings = (0..area.len())
        .filter(|&i| {
            let (from, to) = (area[i], area[(i + 1) % area.len()]);
            intersect_line_2d(point, REALLY_FAR_POINT, [from[0], from[1]], [to[0], to[1]])
        })
        .count();
    crossings % 2 == 1
}

/// `handleObjectsOnBridgeOnDie`: what is still on the bridge's layer, on the
/// ground below it and inside it, joins the ground layer, and falls if it
/// has physics or dies if it has not.
fn handle_objects_on_bridge_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let bridge_pos = list.objects[object].position;
    let Some(bridge) = find_bridge_at(list, bridge_pos) else {
        return Ok(());
    };
    let layer = list.bridges[bridge].layer;
    let info = &list.bridges[bridge].info;
    let polygon = [info.from_left, info.from_right, info.to_right, info.to_left];
    let low_z = polygon.iter().fold(polygon[0][2], |low, p| low.min(p[2]));
    let radius = iron_dunes_core::fast_math::x87_hypot(
        info.to_left[0] - bridge_pos[0],
        info.to_left[1] - bridge_pos[1],
    );
    // `iterateObjectsInRange` with `FROM_CENTER_2D` and `ITER_FASTEST`.
    let found =
        crate::partition::objects_in_range_of_position(list, bridge_pos, radius, |_| Ok(true))?;
    for other in found {
        if source_is(list, ctx, other, "BRIDGE") || source_is(list, ctx, other, "BRIDGE_TOWER") {
            continue;
        }
        let pos = list.objects[other].position;
        let other_layer = list.objects[other].layer;
        // `Object::isAboveTerrain` measures against the layer the object is
        // on, so a unit at the deck's height is not above it; measuring the
        // ground would skip everything standing on the bridge.
        let above_terrain = pos[2]
            - crate::ai::clipped_layer_height(
                &list.bridges,
                &list.pathfinder,
                ctx,
                pos[0],
                pos[1],
                other_layer,
            )?
            > 0.0;
        if above_terrain
            || pos[2] < low_z
            || !point_inside_area_2d(pos, &polygon)
            || other_layer != layer
        {
            continue;
        }
        crate::object::set_layer(list, ctx, other, LAYER_GROUND)?;
        match crate::physics::physics_module(list, ctx, other) {
            Some(p) => {
                if let ModuleState::Physics(physics) = &mut list.objects[other].modules[p].state {
                    physics.flags |= crate::physics::ALLOW_TO_FALL;
                }
            }
            None => crate::death::kill(list, ctx, other)?,
        }
    }
    Ok(())
}

/// `BridgeBehavior::update`: from its death frame on, each timed effect goes
/// off at its delay: at its bone, or a random spot on the bridge when it
/// names none, or the object's position when no bridge is found. The creation
/// list `ParentObject` places by the object itself.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &BridgeBehaviorModuleData,
) -> io::Result<u32> {
    let ModuleState::Bridge { death_frame, .. } = list.objects[object].modules[module].state else {
        unreachable!("a BridgeBehavior");
    };
    if death_frame == 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let death_time = ctx.frame - death_frame;
    let position = list.objects[object].position;
    let bridge = find_bridge_at(list, position);
    let roads = ctx.terrain.and_then(|t| t.roads);
    let height = bridge
        .and_then(|b| roads.and_then(|r| r.find_bridge(&list.bridges[b].template)))
        .map(|road| road.transition_effects_height);
    let spot = |list: &ObjectList, ctx: &mut NewObjectContext<'_>| match (bridge, height) {
        (Some(bridge), Some(height)) => random_surface_position(ctx, list, bridge, height),
        _ => position,
    };
    for fx in &d.fx {
        if death_time == fx.time_and_location_info.delay
            && fx.time_and_location_info.bone_name.is_empty()
        {
            spot(list, ctx);
        }
    }
    for ocl in &d.ocl {
        if death_time != ocl.time_and_location_info.delay {
            continue;
        }
        let bone = &ocl.time_and_location_info.bone_name;
        if bone.as_slice() == b"ParentObject" {
            crate::ocl::create(list, ctx, ocl.effect, object, None, 0)?;
            continue;
        }
        let pos = if bone.is_empty() {
            spot(list, ctx)
        } else {
            crate::contain::single_logical_bone_position(list, ctx, object, bone)?
        };
        crate::ocl::create_at(list, ctx, ocl.effect, object, pos, None, None)?;
    }
    Ok(UPDATE_SLEEP_NONE)
}
