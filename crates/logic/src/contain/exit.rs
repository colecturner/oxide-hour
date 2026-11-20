// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Riders getting out: the door (`OpenContain::update`), `isExitBusy`,
//! `exitObjectViaDoor` and its garrison and exit-path variants
//! (OpenContain.cpp, GarrisonContain.cpp, TransportContain.cpp).

use super::*;

pub(super) fn door_close_countdown(
    list: &mut ObjectList,
    object: usize,
    module: usize,
) -> &mut u32 {
    match &mut list.objects[object].modules[module].state {
        ModuleState::OpenContain {
            door_close_countdown,
            ..
        } => door_close_countdown,
        ModuleState::Garrison(state) => &mut state.door_close_countdown,
        ModuleState::Cave(cave) => &mut cave.door_close_countdown,
        _ => unreachable!("a GarrisonContain, HealContain, TunnelContain or CaveContain module"),
    }
}

/// `OpenContain::update`'s door: when its countdown runs out, the door
/// goes from `DOOR_1_OPENING` to `DOOR_1_CLOSING`.
pub(crate) fn update_door(list: &mut ObjectList, object: usize, module: usize) {
    let countdown = door_close_countdown(list, object, module);
    if *countdown == 0 {
        return;
    }
    *countdown -= 1;
    if *countdown == 0 {
        let c = &mut list.objects[object].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_OPENING")) | condition_bit("DOOR_1_CLOSING");
    }
}

/// `Object::getSingleLogicalBonePosition`: the art's bone of that name
/// (`Drawable::getPristineBonePositions`) through the drawable's
/// transform (`Thing::convertBonePosToWorldPos`), else the object's
/// position.
pub(crate) fn single_logical_bone_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    name: &[u8],
) -> io::Result<[f32; 3]> {
    let bones = pristine_bone_transforms(list, ctx, object, name, 0, 1)?;
    match bones.first() {
        Some(bone) => {
            let transform = object_transform(list, object);
            Ok(transform.bone_pos_to_world_retail(bone.translation()))
        }
        None => Ok(list.objects[object].position),
    }
}

/// `TransportContain::isExitBusy`: exits are spaced out, and some wait to
/// be down. Any other container inherits `OpenContain`'s false: a
/// garrison, a bike, a tunnel or a heal pad.
pub(crate) fn is_exit_busy(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> io::Result<bool> {
    if has_tunnel_contain(list, ctx, container) {
        return Ok(false);
    }
    // `RiderChangeContain::isExitBusy` always extends to FALSE.
    if exit_transport_module(list, ctx, container).is_some_and(|(module, _)| {
        matches!(
            module_data(list, ctx, container, module),
            Some(ModuleData::RiderChangeContain(_))
        )
    }) {
        return Ok(false);
    }
    // `GarrisonContain` does not override `OpenContain::isExitBusy`, which
    // always answers FALSE: every rider may leave on its next update.
    if garrison_module(list, ctx, container).is_some() {
        return Ok(false);
    }
    let Some((module, d)) = transport_module(list, ctx, container) else {
        // `OpenContain::isExitBusy` itself, which every other container
        // inherits. Its exit may still stop by name where that is not
        // ported.
        return Ok(false);
    };
    // `isAboveTerrain()` measures from the container's layer, as in
    // `onRemoving`.
    if d.is_delay_exit_in_air && crate::ai::height_above_terrain(list, ctx, container)? > 0.0 {
        return Ok(true);
    }
    let (ModuleState::Transport(contain) | ModuleState::Overlord(contain)) =
        &list.objects[container].modules[module].state
    else {
        unreachable!("a transport's state");
    };
    Ok(ctx.frame < contain.frame_exit_not_busy)
}

/// `OpenContain::exitObjectViaDoor`: gone, the door open for its time, and
/// out by the next of its exit paths.
pub(crate) fn exit_object_via_door(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if has_tunnel_contain(list, ctx, container) {
        let module = (0..list.objects[container].modules.len())
            .find(|&module| {
                matches!(
                    module_data(list, ctx, container, module),
                    Some(ModuleData::TunnelContain(_) | ModuleData::CaveContain(_))
                )
            })
            .expect("a tunnel's module");
        return exit_tunnel(list, ctx, container, module, rider);
    }
    // `GarrisonContain::exitObjectViaDoor` is its own path: no exit bones,
    // door countdown or exit path cycling.
    if let Some((module, d)) = garrison_module(list, ctx, container) {
        return exit_garrison_via_door(list, ctx, container, module, rider, d);
    }
    // `HealContain` inherits `OpenContain::exitObjectViaDoor`; its door and
    // exit path are the ones `HealContain::update` sends its riders through
    // when they are fully healed.
    if let Some((module, d)) = heal_module(list, ctx, container) {
        return exit_heal(list, ctx, container, module, rider, d);
    }
    let Some((module, d)) = exit_transport_module(list, ctx, container) else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "leaving a container other than a transport is not ported",
        ));
    };
    // `OpenContain::removeFromContain` only removes a rider this container
    // really contains; a bike's new rider, evacuated with the one it
    // replaces before `onContainedBy`, stays on the list, while the rest of
    // the exit still runs for it.
    if list.objects[rider].contained_by == Some(container) {
        remove_from_contain_via_iterator(list, ctx, container, module, rider, d)?;
    } else if list.objects[rider].contained_by.is_some() {
        // An activated Overlord's exit order names the Overlord, but the
        // rider is on its redirected rider's list; `removeFromContain`
        // forwards there.
        remove_from_contain(list, ctx, container, rider)?;
    }
    overlord(list, container, module).door_close_countdown = d.open.door_open_time;
    if d.open.door_open_time != 0 {
        let c = &mut list.objects[container].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_CLOSING")) | condition_bit("DOOR_1_OPENING");
    }
    let exits = d.open.number_of_exit_paths;
    if exits <= 0 {
        add_object_to_pathfind_map(list, ctx, rider);
        return Ok(());
    }
    let which = overlord(list, container, module).which_exit_path;
    let (start, end) = if exits > 1 {
        overlord(list, container, module).which_exit_path = which % exits + 1;
        (
            format!("ExitStart{which:02}").into_bytes(),
            format!("ExitEnd{which:02}").into_bytes(),
        )
    } else {
        (b"ExitStart".to_vec(), b"ExitEnd".to_vec())
    };
    leave_by_exit_path(list, ctx, container, rider, &start, &end)
}

/// `GarrisonContain::exitObjectViaDoor`: unlike the base class, the rider
/// does not use art's exit bones, door countdown or exit paths. It leaves
/// the contain (off its garrison or station point), then starts at the
/// building's center — moved forward or back by its major radius when the
/// rider's locomotor cannot stand there, as for a cliff bunker — and walks
/// to that place from there. A script may instead set the disposition to
/// left or right: the rider then starts in a random pocket beside the
/// building, in its local frame, and walks far out to that side.
pub(super) fn exit_garrison_via_door(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    let enclosing = d.is_enclosing_container;
    // `removeFromContain(exitObj)`, which is `removeFromContainViaIterator`
    // plus `GarrisonContain::onRemoving`: off its point, held flags clear,
    // and the building's apparent controlling player recalculated.
    // `OpenContain::removeFromContain` returns at once for a rider this
    // building does not contain (`ea-OpenContain.cpp:393-411`), so a stale
    // exit order for a rider already out only runs the rest of the exit.
    let contained = list.objects[rider].contained_by == Some(container)
        && garrison(list, container, module)
            .contain
            .contained
            .contains(&rider);
    if contained {
        remove_from_garrison(list, ctx, container, module, rider)?;
    }

    let mut start = list.objects[container].position;
    let angle = list.objects[container].orientation;

    // A rider coming out of a cliff bunker may start inside the cliff.
    // `AIUpdateInterface::getCurLocomotor` is null before the AI has one.
    if let Some(ai) = ai_module(list, rider) {
        if let Some(surfaces) = current_locomotor_surfaces(list, ctx, rider, ai) {
            if !valid_movement_terrain(list, surfaces, start) {
                let offset = list.objects[container].geometry.major_radius;
                start[0] -= iron_dunes_core::fast_math::x87_mul_ext(
                    offset,
                    iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
                );
                start[1] -= iron_dunes_core::fast_math::x87_mul_ext(
                    offset,
                    iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
                );
                if !valid_movement_terrain(list, surfaces, start) {
                    start[0] += iron_dunes_core::fast_math::x87_mul_ext(
                        2.0 * offset,
                        iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
                    );
                    start[1] += iron_dunes_core::fast_math::x87_mul_ext(
                        2.0 * offset,
                        iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
                    );
                    if !valid_movement_terrain(list, surfaces, start) {
                        start = list.objects[container].position;
                    }
                }
            }
        }
    }

    let disposition = garrison(list, container, module).evac_disposition;
    let mut end;
    if disposition == EVAC_TO_LEFT || disposition == EVAC_TO_RIGHT {
        let scalar = if disposition == EVAC_TO_LEFT {
            1.0
        } else {
            -1.0
        };
        let half_length = list.objects[container].geometry.major_radius;
        let half_width = list.objects[container].geometry.minor_radius;
        // A rectangular pocket acts as the doorway; the walk-to point is
        // well out to the side so the riders spread out.
        let door_x = ctx.random.real_f32(-half_length / 4.0, half_length / 4.0);
        let door_y = ctx.random.real_f32(half_width / 2.0, half_width * 2.0) * scalar;
        let walk_x = ctx.random.real_f32(-half_length, half_length);
        let walk_y = half_width * 10.0 * scalar;
        let transform = object_transform(list, container);
        start = transform.transform_vector([door_x, door_y, 0.0]);
        end = transform.transform_vector([walk_x, walk_y, 0.0]);
        set_position(list, ctx, rider, start)?;
        set_orientation(list, ctx, rider, angle)?;
    } else {
        // EVAC_BURST_FROM_CENTER, and any other value: an enclosing
        // garrison puts its rider at the center, on the ground rather than
        // at a station point's height. A non-enclosing garrison already put
        // its rider on the ground at its station in `onRemoving`, and this
        // path leaves it there.
        if enclosing {
            let ground = ground_height(ctx.terrain, start[0], start[1]);
            set_position(list, ctx, rider, [start[0], start[1], ground])?;
        }
        set_orientation(list, ctx, rider, angle)?;
        end = start;
    }
    add_object_to_pathfind_map(list, ctx, rider);
    if let Some(ai) = ai_module(list, rider) {
        let _ = adjust_to_possible_destination(list, ctx, rider, &mut end)?;
        let id = list.objects[container].id;
        ai_follow_path(
            list,
            ctx,
            rider,
            ai,
            vec![end],
            id,
            CommandSource::Ai,
            false,
        )?;
        let layer = crate::object::layer_for_destination(list, ctx, end)?;
        update_goal(list, ctx, rider, end, layer)?;
    }
    // `GarrisonContain::exitObjectViaDoor` recalculates once more after
    // sending the rider out.
    recalc_apparent_controlling_player(list, ctx, container, module)?;
    Ok(())
}

/// The end of `OpenContain::exitObjectViaDoor` with exit paths: the object
/// goes to the art's start bone facing the container's way and on its layer,
/// and is added to the pathfinder's map. A unit ignores no obstacle, ignores
/// collisions for a second, and heads for the end bone, moved to the nearest
/// place it can stand, twice over (no rally point is ever set here): it
/// follows that path, ignoring the container, and claims its end. While it
/// starts to follow, it cannot fall, or it would not path. A vehicle container
/// whose AI is idle leaves the pathfinder's map and comes back first.
pub(super) fn leave_by_exit_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    exit: usize,
    start_bone: &[u8],
    end_bone: &[u8],
) -> io::Result<()> {
    let physics = physics_module(list, ctx, exit);
    let can_fall = physics.is_some_and(|p| {
        matches!(&list.objects[exit].modules[p].state,
            ModuleState::Physics(physics) if physics.flags & ALLOW_TO_FALL != 0)
    });
    let Some((ai, end, _)) = place_at_exit(list, ctx, container, exit, start_bone, end_bone)?
    else {
        return Ok(());
    };
    let set_fall = |list: &mut ObjectList, on: bool| {
        if let Some(p) = physics {
            if let ModuleState::Physics(physics) = &mut list.objects[exit].modules[p].state {
                if on {
                    physics.flags |= ALLOW_TO_FALL;
                } else {
                    physics.flags &= !ALLOW_TO_FALL;
                }
            }
        }
    };
    set_fall(list, false);
    let id = list.objects[container].id;
    // Twice over in case units stack up, then `m_rallyPoint` when one was
    // set (`OpenContain::exitObjectViaDoor`, reference/ea-OpenContain.cpp:1024-1029).
    let mut path = vec![end, end];
    if let Some(rally) = contain_rally_point(list, ctx, container) {
        path.push(rally);
    }
    ai_follow_path(list, ctx, exit, ai, path, id, CommandSource::Ai, false)?;
    let layer = crate::object::layer_for_destination(list, ctx, end)?;
    update_goal(list, ctx, exit, end, layer)?;
    set_fall(list, can_fall);
    Ok(())
}

/// `OpenContain::exitObjectInAHurry`'s exit path, for a tunnel network
/// guard leaving to fight: as [`leave_by_exit_path`], but without the
/// allow-to-fall toggle, with the bone's own end ahead of the adjusted
/// one, and through `doQuickExit`, so the rider's state stays as it is
/// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/
/// Object/Contain/OpenContain.cpp:1060-1136`).
pub(super) fn leave_in_a_hurry(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    exit: usize,
    start_bone: &[u8],
    end_bone: &[u8],
) -> io::Result<()> {
    let Some((ai, end, bone_end)) =
        place_at_exit(list, ctx, container, exit, start_bone, end_bone)?
    else {
        return Ok(());
    };
    let mut path = vec![bone_end, end];
    if let Some(rally) = contain_rally_point(list, ctx, container) {
        path.push(rally);
    }
    crate::ai::moving::do_quick_exit(list, ctx, exit, ai, path)?;
    let layer = crate::object::layer_for_destination(list, ctx, end)?;
    update_goal(list, ctx, exit, end, layer)
}

/// What `place_at_exit` leaves for the exit path: the rider's AI module,
/// its adjusted end and the end bone's own position.
pub(super) type ExitPlacement = (usize, [f32; 3], [f32; 3]);

/// The start of both `OpenContain` exits: the rider stands at the start
/// bone facing as the container does, on its layer, and goes into the
/// pathfind map. With an AI, an idle vehicle container leaves the map,
/// and the rider forgets the obstacle it ignored, ignores collisions for a
/// second and has the end bone adjusted to a place it can stand. Returns
/// the AI module, the adjusted end and the bone's own end.
pub(super) fn place_at_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    exit: usize,
    start_bone: &[u8],
    end_bone: &[u8],
) -> io::Result<Option<ExitPlacement>> {
    let start = single_logical_bone_position(list, ctx, container, start_bone)?;
    let mut end = single_logical_bone_position(list, ctx, container, end_bone)?;
    let bone_end = end;
    let angle = list.objects[container].orientation;
    set_position(list, ctx, exit, start)?;
    set_orientation(list, ctx, exit, angle)?;
    list.objects[exit].layer = list.objects[container].layer;
    add_object_to_pathfind_map(list, ctx, exit);
    let Some(ai) = ai_module(list, exit) else {
        return Ok(None);
    };
    let thing = &ctx.things.templates[list.objects[container].template];
    // `ChinookAIUpdate::isIdle` asks its container now whether anyone wants
    // to enter or leave it, and the rider leaving is still in `AIExitState`
    // here (`OpenContain::onObjectWantsToEnterOrExit`, cleared in its
    // `onExit`), so a landed Chinook stays on the pathfind map.
    let container_idle =
        ai_module(list, container).is_some_and(|m| crate::ai::is_idle_now(list, container, m));
    if container_idle && kind_of!(thing, "VEHICLE") {
        let at = list.objects[container].position;
        crate::pathfind::remove_unit_from_pathfind_map(list, ctx, container)?;
        crate::pathfind::update_pos(list, ctx, container, at)?;
        let layer = crate::object::layer_for_destination(list, ctx, at)?;
        update_goal(list, ctx, container, at, layer)?;
    }
    let frame = ctx.frame;
    let ModuleState::Ai(state) = &mut list.objects[exit].modules[ai].state else {
        unreachable!("an AI module");
    };
    state.ignore_obstacle = crate::object::INVALID_ID;
    state.ignore_collisions_until = frame + LOGICFRAMES_PER_SECOND;
    adjust_to_possible_destination(list, ctx, exit, &mut end)?;
    Ok(Some((ai, end, bone_end)))
}
