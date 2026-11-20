// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GarrisonContain`: station and garrison points, adding and removing
//! riders, healing them, and the best fire point toward a victim
//! (GarrisonContain.cpp).

use super::*;

/// `GarrisonContain::loadStationGarrisonPoints`: its `STATION` bones as a
/// pristine garrisoned building has them, all vacant. Up to its capacity.
pub(super) fn load_station_garrison_points(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    let damage = condition_bit("REALLYDAMAGED")
        | condition_bit("RUBBLE")
        | condition_bit("SPECIAL_DAMAGED")
        | condition_bit("DAMAGED");
    let condition = (crate::art::model_condition(list, ctx, container)? & !damage)
        | condition_bit("GARRISONED");
    let max = d.open.contain_max.max(0) as usize;
    let bones = crate::art::pristine_bone_transforms_for_condition(
        list, ctx, container, condition, b"STATION", 1, max,
    );
    let transform = object_transform(list, container);
    let state = garrison(list, container, module);
    state.stations = bones?
        .iter()
        .map(|bone| {
            (
                transform.bone_pos_to_world_retail(bone.translation()),
                crate::object::INVALID_ID,
            )
        })
        .collect();
    state.stations_loaded = true;
    Ok(())
}

/// `GarrisonContain::positionObjectsAtStationGarrisonPoints`: each stays at the
/// station it has, or takes a vacant one (`pickAStationForMe`), from next time on.
pub(super) fn position_objects_at_stations(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    if !garrison(list, container, module).stations_loaded {
        load_station_garrison_points(list, ctx, container, module, d)?;
    }
    for rider in garrison(list, container, module).contain.contained.clone() {
        let id = list.objects[rider].id;
        let state = garrison(list, container, module);
        match state.stations.iter().find(|(_, occupant)| *occupant == id) {
            Some(&(position, _)) => set_position(list, ctx, rider, position)?,
            None => {
                if let Some(vacant) = state
                    .stations
                    .iter_mut()
                    .find(|(_, occupant)| *occupant == crate::object::INVALID_ID)
                {
                    vacant.1 = id;
                }
            }
        }
    }
    Ok(())
}

/// `OpenContain::addToContain` of a `GarrisonContain`, then its
/// `onContaining`: held, with a garrisoned weapon; the building can attack and
/// joins the rider's player. An enclosing one's riders go to its center, out of
/// the world; another's stay in sight, at its station points.
pub(super) fn add_to_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    if crate::sticky_bomb::stopped_by_booby_trap(list, ctx, container, rider)? {
        return Ok(());
    }
    if list.objects[rider].contained_by.is_some() {
        return Ok(());
    }
    let enclosing = d.is_enclosing_container;
    let thing = &ctx.things.templates[list.objects[rider].template];
    let player = controlling_player(list, ctx, rider);
    let contain = &mut garrison(list, container, module).contain;
    contain.contained.push(rider);
    if kind_of!(thing, "STEALTH_GARRISON") {
        contain.stealth_units_contained += 1;
    }
    contain.player_entered_mask = 1 << player;
    if enclosing {
        remove_obj_from_world(list, ctx, rider)?;
    }
    // `OpenContain::addToContain` redeploys before `onContaining`, which
    // begins with `OpenContain::onContaining`.
    redeploy_garrison(list, ctx, container, module, d)?;
    let load_sounds = garrison(list, container, module)
        .contain
        .load_sounds_enabled;
    open_contain_on_containing(list, ctx, container, load_sounds);
    set_disabled(list, rider, DISABLED_HELD, ctx);
    list.objects[container].status |= status_bit!("CAN_ATTACK");
    crate::weapon::set_weapon_bonus_condition(
        list,
        ctx,
        rider,
        WEAPONBONUSCONDITION_GARRISONED,
        true,
    )?;
    if enclosing {
        let position = list.objects[container].position;
        set_position(list, ctx, rider, position)?;
    }
    // `recordBuildingGarrisoned()`.
    let player = controlling_player(list, ctx, rider);
    if let Some(stats) = crate::academy::stats(ctx, player) {
        stats.structures_garrisoned += 1;
    }
    recalc_apparent_controlling_player(list, ctx, container, module)?;
    if !enclosing && !garrison(list, container, module).stations_loaded {
        load_station_garrison_points(list, ctx, container, module, d)?;
    }
    // `Object::onContainedBy` masks the rider only when
    // `GarrisonContain::isEnclosingContainerFor` (its module's
    // `IsEnclosingContainer`) says so: a fire base's riders stay targetable.
    on_contained_by(list, ctx, container, rider, enclosing);
    // `doLoadSound`, after `onContainedBy`.
    let load_sounds = load_sounds_enabled(list, container, module);
    open_contain_load_sound(list, ctx, container, module, true, load_sounds);
    Ok(())
}

/// `GarrisonContain::recalcApparentControllingPlayer`: the first time, the
/// building's team is remembered; it then joins its first rider's player, or
/// with no one inside goes back. The garrison points it would load are read
/// when a rider has something to shoot at, which is not ported.
pub(super) fn recalc_apparent_controlling_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> io::Result<()> {
    let own_team = list.objects[container].team;
    let state = garrison(list, container, module);
    let original = *state.original_team.get_or_insert(own_team);
    let team = match state.contain.contained.first().copied() {
        Some(rider) => {
            let player = controlling_player(list, ctx, rider);
            ctx.players.players[player].default_team
        }
        None => Some(original),
    };
    if let Some(team) = team {
        crate::capture::set_team(list, ctx, container, team)?;
    }
    Ok(())
}

/// `OpenContain::removeFromContainViaIterator` of a `GarrisonContain`, then
/// its `onRemoving`: no longer held or with its garrisoned weapon, and with
/// the last gone the building goes back to its team and cannot attack. A
/// stealthed rider is not exposed as it dies. Those at fire points are not
/// ported, so none is at one.
pub(super) fn remove_from_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[rider].template];
    let contain = &mut garrison(list, container, module).contain;
    contain.contained.retain(|&r| r != rider);
    if kind_of!(thing, "STEALTH_GARRISON") {
        contain.stealth_units_contained -= 1;
    }
    let empty = contain.contained.is_empty();
    let enclosing = match module_data(list, ctx, container, module) {
        Some(ModuleData::GarrisonContain(d)) => d.is_enclosing_container,
        _ => true,
    };
    // `doUnloadSound`, then onRemoving: off its fire point, after
    // `OpenContain::onRemoving`.
    open_contain_load_sound(list, ctx, container, module, false, true);
    open_contain_on_removing(list, ctx, container, rider);
    if enclosing {
        remove_from_point(list, ctx, container, module, rider, None)?;
    }
    if enclosing {
        register_object(list, rider);
        add_object_to_pathfind_map(list, ctx, rider);
    }
    let (position, layer) = (
        list.objects[container].position,
        list.objects[container].layer,
    );
    if enclosing {
        set_position(list, ctx, rider, position)?;
    }
    set_layer(list, ctx, rider, layer)?;
    if !enclosing {
        // removeObjectFromStationPoint, down to the ground.
        let id = list.objects[rider].id;
        for station in &mut garrison(list, container, module).stations {
            if station.1 == id {
                station.1 = crate::object::INVALID_ID;
            }
        }
        let [x, y, _] = list.objects[rider].position;
        let ground = ground_height(ctx.terrain, x, y);
        set_position(list, ctx, rider, [x, y, ground])?;
    }
    crate::weapon::set_weapon_bonus_condition(
        list,
        ctx,
        rider,
        WEAPONBONUSCONDITION_GARRISONED,
        false,
    )?;
    clear_disabled(list, rider, DISABLED_HELD, ctx);
    if empty {
        if let Some(team) = garrison(list, container, module).original_team.take() {
            crate::capture::set_team(list, ctx, container, team)?;
        }
        list.objects[container].status &= !crate::death::status_bit("CAN_ATTACK");
    }
    recalc_apparent_controlling_player(list, ctx, container, module)?;
    on_removed_from(list, ctx, rider);
    Ok(())
}

/// `GarrisonContain::update`, with `OpenContain`'s: the entered mask clears
/// and the door closes, and the dead leave. Riders are matched to stations or
/// fire points (whose positions are loaded on first need rather than as the
/// first rider enters; they depend only on the building's art), and
/// redeployed as the model changes. A healing garrison heals each
/// rider from no source, and a mobile garrison whose object is mobile moves
/// each rider to the container's position.
pub(crate) fn update_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<u32> {
    garrison(list, object, module).contain.player_entered_mask = 0;
    // monitorConditionChanges: a changed model redeploys the riders.
    let condition = crate::art::model_condition(list, ctx, object)?;
    if condition != garrison(list, object, module).condition_state {
        redeploy_garrison(list, ctx, object, module, d)?;
        garrison(list, object, module).condition_state = condition;
    }
    update_door(list, object, module);
    let riders = garrison(list, object, module).contain.contained.clone();
    for &rider in &riders {
        if list.objects[rider].effectively_dead {
            remove_from_garrison(list, ctx, object, module, rider)?;
        }
    }
    match_garrison(list, ctx, object, module, d)?;
    if d.heal_objects {
        heal_garrison_objects(list, ctx, object, module, d.frames_for_full_heal)?;
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    let mobile = !kind_of!(thing, "IMMOBILE") && list.objects[object].disabled_mask == 0;
    if d.mobile_garrison && mobile {
        move_objects_with_me(list, ctx, object, module)?;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `GarrisonContain::matchObjectsToGarrisonPoints`: riders of a container
/// that keeps them in sight stay at their stations; an enclosing one's move
/// between its fire points.
pub(super) fn match_garrison(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    if !d.is_enclosing_container {
        position_objects_at_stations(list, ctx, container, module, d)
    } else {
        match_objects_to_garrison_points(list, ctx, container, module)
    }
}

/// `GarrisonContain::redeployOccupants`, as a rider enters, as the model
/// changes and as the building moves or its turret turns
/// (`containReactToTransformChange`): the station points are forgotten and
/// reloaded from the current art, every rider is matched again, and each
/// fire point's rider keeps the frame it was first placed. Forgetting the
/// stations deals them out again in the riders' order, so riders move up
/// into a station someone left.
pub(super) fn redeploy_garrison(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    let placed: Vec<GarrisonPoint> = garrison(list, container, module)
        .points
        .as_ref()
        .map(|p| p.data.iter().flatten().copied().collect())
        .unwrap_or_default();
    garrison(list, container, module).stations_loaded = false;
    match_garrison(list, ctx, container, module, d)?;
    if garrison(list, container, module).points.is_none() {
        return Ok(());
    }
    for point in placed {
        let Some(rider) = list.find(point.object) else {
            continue;
        };
        if let Some(index) = point_index_of(list, container, module, rider) {
            if let Some(data) = points(list, container, module).data[index].as_mut() {
                data.place_frame = point.place_frame;
            }
        }
    }
    Ok(())
}

/// `GarrisonContain::healObjects`.
pub(super) fn heal_garrison_objects(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    frames_for_full_heal: f32,
) -> io::Result<()> {
    for rider in garrison(list, container, module).contain.contained.clone() {
        heal_single_object(list, ctx, rider, frames_for_full_heal)?;
    }
    Ok(())
}

/// `GarrisonContain::healSingleObject`: before the rider has been inside
/// `framesForFullHeal` frames it gains `maxHealth / framesForFullHeal`
/// each frame; from then on its health is set to max to be sure. The
/// healing source is unset in this path (unlike a transport's regen).
pub(super) fn heal_single_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    rider: usize,
    frames_for_full_heal: f32,
) -> io::Result<()> {
    let o = &list.objects[rider];
    let max = crate::body::max_health(o);
    let elapsed = ctx.frame.wrapping_sub(o.contained_by_frame) as f32;
    let amount = if elapsed >= frames_for_full_heal {
        max
    } else {
        max / frames_for_full_heal
    };
    crate::body::attempt_healing(list, ctx, rider, amount, None)
}

/// `GarrisonContain::moveObjectsWithMe`: each rider goes to the container's
/// position.
pub(super) fn move_objects_with_me(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> io::Result<()> {
    let position = list.objects[container].position;
    for rider in garrison(list, container, module).contain.contained.clone() {
        set_position(list, ctx, rider, position)?;
    }
    Ok(())
}

/// `MAX_GARRISON_POINTS`.
pub(super) const MAX_GARRISON_POINTS: usize = 40;

/// `GarrisonPointData`, without its gun barrel drawable: who stands at the
/// point, at what it fires and since when.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GarrisonPoint {
    pub object: crate::object::ObjectId,
    pub target: crate::object::ObjectId,
    pub place_frame: u32,
}

/// `m_garrisonPoint`, `m_garrisonPointData` and `m_garrisonPointsInUse`,
/// once loaded: the points for pristine, damaged and really damaged.
#[derive(Debug, Clone, PartialEq)]
pub struct GarrisonPoints {
    pub positions: [Vec<[f32; 3]>; 3],
    pub data: Vec<Option<GarrisonPoint>>,
    pub in_use: usize,
}

/// `GarrisonContain::loadGarrisonPoints`: every point at the building's
/// position, then its `FIREPOINT` bones as the garrisoned building has them
/// pristine, damaged and really damaged. The drawable's flags are switched in
/// turn and only restored at the end, so each switch keeps what the last one
/// set: the damaged and really damaged lookups are garrisoned too. The
/// switches stand in for the body's own damage condition, whatever it is.
pub(super) fn load_garrison_points(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> io::Result<()> {
    let center = list.objects[container].position;
    let transform = object_transform(list, container);
    let bits = |names: &[&str]| names.iter().fold(0u128, |c, n| c | condition_bit(n));
    let steps = [
        (
            bits(&["REALLYDAMAGED", "RUBBLE", "SPECIAL_DAMAGED", "DAMAGED"]),
            bits(&["GARRISONED"]),
        ),
        (
            bits(&["REALLYDAMAGED", "RUBBLE", "SPECIAL_DAMAGED"]),
            bits(&["DAMAGED"]),
        ),
        (
            bits(&["RUBBLE", "SPECIAL_DAMAGED", "DAMAGED"]),
            bits(&["REALLYDAMAGED"]),
        ),
    ];
    let mut condition = crate::art::model_condition(list, ctx, container)?;
    let mut positions: [Vec<[f32; 3]>; 3] = Default::default();
    for (index, (clear, set)) in steps.into_iter().enumerate() {
        condition = (condition & !clear) | set;
        let bones = crate::art::pristine_bone_transforms_for_condition(
            list,
            ctx,
            container,
            condition,
            b"FIREPOINT",
            1,
            MAX_GARRISON_POINTS,
        )?;
        let mut points = vec![center; MAX_GARRISON_POINTS];
        for (point, bone) in points.iter_mut().zip(bones.iter()) {
            *point = transform.bone_pos_to_world_retail(bone.translation());
        }
        positions[index] = points;
    }
    garrison(list, container, module).points = Some(Box::new(GarrisonPoints {
        positions,
        data: vec![None; MAX_GARRISON_POINTS],
        in_use: 0,
    }));
    Ok(())
}

pub(super) fn points(
    list: &mut ObjectList,
    container: usize,
    module: usize,
) -> &mut GarrisonPoints {
    garrison(list, container, module)
        .points
        .as_deref_mut()
        .expect("loaded garrison points")
}

/// `findConditionIndex`: by the building's damage.
pub(super) fn find_condition_index(list: &ObjectList, container: usize) -> usize {
    match crate::body::damage_state(list, container) {
        0 => 0,
        1 => 1,
        _ => 2,
    }
}

/// `findClosestFreeGarrisonPointIndex`.
pub(super) fn find_closest_free_point(
    p: &GarrisonPoints,
    condition: usize,
    target: [f32; 3],
) -> Option<usize> {
    if p.in_use == MAX_GARRISON_POINTS {
        return None;
    }
    let mut closest: Option<(usize, f32)> = None;
    for i in 0..MAX_GARRISON_POINTS {
        if p.data[i].is_none() {
            let d = dist_sqr_3d(target, p.positions[condition][i]);
            if closest.is_none_or(|(_, best)| d < best) {
                closest = Some((i, d));
            }
        }
    }
    closest.map(|(i, _)| i)
}

/// `GarrisonContain::calcBestGarrisonPosition` of an enclosing garrison: the
/// free point, for the building's damage, closest to the target. Points not
/// yet loaded are all at the origin, as the constructor zeroes them.
pub(crate) fn calc_best_garrison_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    target: [f32; 3],
) -> Option<[f32; 3]> {
    let (module, _) = garrison_module(list, ctx, container)?;
    let ModuleState::Garrison(state) = &list.objects[container].modules[module].state else {
        return None;
    };
    let condition = find_condition_index(list, container);
    match state.points.as_deref() {
        Some(p) => find_closest_free_point(p, condition, target).map(|i| p.positions[condition][i]),
        None => Some([0.0; 3]),
    }
}

/// `AIUpdateInterface::getCurrentVictimPos`: while attacking with no
/// victim recorded (a position, or an object attack not yet updated), the
/// machine's goal position.
pub(super) fn current_victim_pos(list: &ObjectList, rider: usize, ai: usize) -> Option<[f32; 3]> {
    if list.objects[rider].status & status_bit!("IS_ATTACKING") == 0 {
        return None;
    }
    let state = crate::ai::ai(list, rider, ai);
    if state.current_victim != crate::object::INVALID_ID {
        return None;
    }
    Some(state.machine.as_ref().map_or([0.0; 3], |m| m.goal_position))
}

/// `GarrisonContain.cpp`'s `calcDistSqr`. The compiled sum adds the z and y
/// squares first and the x square last (`calcDistSqr` at 0x664770 and its
/// inlined copies in the or16 build), unlike the source's x + y + z.
pub(super) fn dist_sqr_3d(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[2] * d[2] + d[1] * d[1]) + d[0] * d[0]
}

/// `getObjectGarrisonPointIndex`.
pub(super) fn point_index_of(
    list: &mut ObjectList,
    container: usize,
    module: usize,
    rider: usize,
) -> Option<usize> {
    let id = list.objects[rider].id;
    points(list, container, module)
        .data
        .iter()
        .position(|d| d.is_some_and(|d| d.object == id))
}

/// `putObjectAtGarrisonPoint`, without its gun barrel.
#[allow(clippy::too_many_arguments)]
pub(super) fn put_at_point(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    target: crate::object::ObjectId,
    condition: usize,
    index: usize,
) -> io::Result<()> {
    let p = points(list, container, module);
    if p.data[index].is_some() {
        return Ok(());
    }
    let pos = p.positions[condition][index];
    set_position(list, ctx, rider, pos)?;
    let object = list.objects[rider].id;
    let p = points(list, container, module);
    p.data[index] = Some(GarrisonPoint {
        object,
        target,
        place_frame: ctx.frame,
    });
    p.in_use += 1;
    Ok(())
}

/// `putObjectAtBestGarrisonPoint`: unless already at one, at the free point
/// nearest the target.
pub(super) fn put_at_best_point(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    target: Option<usize>,
    target_pos: [f32; 3],
) -> io::Result<()> {
    let target_pos = target.map_or(target_pos, |t| list.objects[t].position);
    if point_index_of(list, container, module, rider).is_some() {
        return Ok(());
    }
    let condition = find_condition_index(list, container);
    let Some(index) =
        find_closest_free_point(points(list, container, module), condition, target_pos)
    else {
        return Ok(());
    };
    let id = target.map_or(crate::object::INVALID_ID, |t| list.objects[t].id);
    put_at_point(list, ctx, container, module, rider, id, condition, index)
}

/// `removeObjectFromGarrisonPoint`, searching if no index is given: back to
/// the building's center.
pub(super) fn remove_from_point(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    index: Option<usize>,
) -> io::Result<()> {
    if garrison(list, container, module).points.is_none() {
        return Ok(());
    }
    let index = index.or_else(|| point_index_of(list, container, module, rider));
    let Some(index) = index else {
        return Ok(());
    };
    let p = points(list, container, module);
    p.data[index] = None;
    p.in_use -= 1;
    let center = list.objects[container].position;
    set_position(list, ctx, rider, center)
}

/// `GarrisonContain::attemptBestFirePointPosition`: off its point, to the
/// best one for the target (an object or a position), and kept there only
/// if in range.
pub(super) fn attempt_best_fire_point(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    target: Option<usize>,
    target_pos: [f32; 3],
    in_range: impl Fn(&ObjectList) -> io::Result<bool>,
) -> io::Result<bool> {
    let Some((module, _)) = garrison_module(list, ctx, container) else {
        return Ok(false);
    };
    if garrison(list, container, module).points.is_none() {
        load_garrison_points(list, ctx, container, module)?;
    }
    remove_from_point(list, ctx, container, module, rider, None)?;
    put_at_best_point(list, ctx, container, module, rider, target, target_pos)?;
    if in_range(list)? {
        return Ok(true);
    }
    remove_from_point(list, ctx, container, module, rider, None)?;
    Ok(false)
}

/// `GarrisonContain::attemptBestFirePointPosition` at a victim: off its point,
/// to the best one for the victim, and kept there only if in range.
pub(crate) fn attempt_best_fire_point_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    victim: usize,
    in_range: impl Fn(&ObjectList) -> io::Result<bool>,
) -> io::Result<bool> {
    attempt_best_fire_point(
        list,
        ctx,
        container,
        rider,
        Some(victim),
        [0.0; 3],
        in_range,
    )
}

/// `GarrisonContain::attemptBestFirePointPosition` at a position: off its
/// point, to the best one for the position, and kept there only if in range.
pub(crate) fn attempt_best_fire_point_position_at(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    target_pos: [f32; 3],
    in_range: impl Fn(&ObjectList) -> io::Result<bool>,
) -> io::Result<bool> {
    attempt_best_fire_point(list, ctx, container, rider, None, target_pos, in_range)
}

pub(super) fn garrison_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    container: usize,
) -> Option<(usize, &'a GarrisonContainModuleData)> {
    (0..list.objects[container].modules.len()).find_map(|m| {
        match module_data(list, ctx, container, m) {
            Some(ModuleData::GarrisonContain(d)) => Some((m, d)),
            _ => None,
        }
    })
}

pub(super) fn heal_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    container: usize,
) -> Option<(usize, &'a HealContainModuleData)> {
    (0..list.objects[container].modules.len()).find_map(|m| {
        match module_data(list, ctx, container, m) {
            Some(ModuleData::HealContain(d)) => Some((m, d)),
            _ => None,
        }
    })
}

/// `matchObjectsToGarrisonPoints` of an enclosing garrison: riders no longer
/// attacking, or whose goal is out of range, leave their points; riders with
/// victims take the best free ones; and those at points move to closer ones
/// as they free up (`trackTargets`; the gun barrels are the client's).
pub(super) fn match_objects_to_garrison_points(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> io::Result<()> {
    // The points are loaded once someone is inside; until then there is
    // nothing to match.
    if garrison(list, container, module).points.is_none() {
        if garrison(list, container, module)
            .contain
            .contained
            .is_empty()
        {
            return Ok(());
        }
        load_garrison_points(list, ctx, container, module)?;
    }
    // removeInvalidObjectsFromGarrisonPoints.
    if points(list, container, module).in_use != 0 {
        for i in 0..MAX_GARRISON_POINTS {
            let Some(point) = points(list, container, module).data[i] else {
                continue;
            };
            let Some(rider) = list.find(point.object) else {
                continue;
            };
            let mut valid = true;
            if let Some(ai) = crate::pathfind::ai_module(list, rider) {
                // `ai->getGoalObject()`: an attack keeps its victim in the
                // port's attack state, not on the machine.
                let goal = crate::ai::attack::goal_object(list, rider, ai);
                if let Some(goal) = list.find(goal) {
                    valid = match crate::ai::attack::current_weapon_template(list, ctx, rider) {
                        Some(weapon) => {
                            crate::ai::mood::within_attack_range(list, ctx, rider, goal, weapon)?
                        }
                        None => false,
                    };
                }
            }
            let attacking = list.objects[rider].status & status_bit!("IS_ATTACKING") != 0;
            if !attacking || !valid {
                remove_from_point(list, ctx, container, module, rider, Some(i))?;
            }
        }
    }
    // addValidObjectsToGarrisonPoints: at the victim, or else at the
    // victim's position.
    let riders = garrison(list, container, module).contain.contained.clone();
    for &rider in &riders {
        if let Some(ai) = crate::pathfind::ai_module(list, rider) {
            if let Some(victim) = list.find(crate::ai::ai(list, rider, ai).current_victim) {
                put_at_best_point(list, ctx, container, module, rider, Some(victim), [0.0; 3])?;
            } else if let Some(pos) = current_victim_pos(list, rider, ai) {
                put_at_best_point(list, ctx, container, module, rider, None, pos)?;
            }
        }
    }
    // trackTargets.
    let condition = find_condition_index(list, container);
    for &rider in &riders {
        let Some(ours) = point_index_of(list, container, module, rider) else {
            continue;
        };
        let Some(ai) = crate::pathfind::ai_module(list, rider) else {
            continue;
        };
        let victim = list.find(crate::ai::ai(list, rider, ai).current_victim);
        let victim_pos = match victim {
            Some(victim) => list.objects[victim].position,
            None => match current_victim_pos(list, rider, ai) {
                Some(pos) => pos,
                None => continue,
            },
        };
        let our_pos = list.objects[rider].position;
        let p = points(list, container, module);
        if let Some(new) = find_closest_free_point(p, condition, victim_pos) {
            if dist_sqr_3d(victim_pos, p.positions[condition][new])
                < dist_sqr_3d(victim_pos, our_pos)
            {
                remove_from_point(list, ctx, container, module, rider, Some(ours))?;
                let id = victim.map_or(crate::object::INVALID_ID, |v| list.objects[v].id);
                put_at_point(list, ctx, container, module, rider, id, condition, new)?;
            }
        }
    }
    Ok(())
}
