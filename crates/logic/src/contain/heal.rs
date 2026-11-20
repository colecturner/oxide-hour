// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `HealContain`: riders healed inside, then put out (HealContain.cpp).

use super::*;

/// `OpenContain::addToContain` of a `HealContain`: no transport state, so
/// the riders are only marked contained by the pad, out of the world, and
/// `redeployOccupants` puts every rider, the new one last in the list, at
/// the fire points (at its center without any). The base `onContaining`
/// and `onContainedBy` follow; the load sound is the client's.
pub(super) fn add_to_heal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if crate::sticky_bomb::stopped_by_booby_trap(list, ctx, container, rider)? {
        return Ok(());
    }
    if list.objects[rider].contained_by.is_some() {
        return Ok(());
    }
    remove_obj_from_world(list, ctx, rider)?;
    let mut riders = heal_riders(list, container);
    riders.push(rider);
    let (module, d) = heal_module(list, ctx, container).expect("a HealContain");
    let in_turret = d.open.passengers_in_turret;
    put_at_fire_points(list, ctx, container, module, &riders, in_turret)?;
    let layer = list.objects[container].layer;
    set_layer(list, ctx, rider, layer)?;
    on_contained_by(list, ctx, container, rider, true);
    Ok(())
}

/// The riders of a `HealContain`: the objects naming it as their container,
/// in the order they entered. The original keeps its own insertion-ordered
/// list; the frame each rider entered stands in for it, ties in object order.
pub(super) fn heal_riders(list: &ObjectList, container: usize) -> Vec<usize> {
    contained_by_riders(list, container)
}

/// The objects naming `container` as theirs, in the order they entered. The
/// original keeps its own insertion-ordered list; the frame each rider
/// entered stands in for it, ties in object order. Plain `OpenContain` and
/// `MobNexusContain` keep no state of their own in this port, so this is
/// their contained list too.
pub(crate) fn contained_by_riders(list: &ObjectList, container: usize) -> Vec<usize> {
    let mut riders = list.riders_of(container);
    riders.sort_by_key(|&rider| (list.objects[rider].contained_by_frame, rider));
    riders
}

/// `HealContain::update`: `OpenContain::update` redeploys the riders when
/// the pad's model condition has changed since it last looked
/// (`monitorConditionChanges`, reference/ea-OpenContain.cpp:200-218) and
/// counts its door down; then each rider heals, and one that has been
/// inside `TimeForFullHeal` frames is put out through a door.
pub(crate) fn update_heal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &HealContainModuleData,
) -> io::Result<()> {
    let condition = model_condition(list, ctx, container)?;
    let ModuleState::OpenContain {
        condition_state, ..
    } = &mut list.objects[container].modules[module].state
    else {
        unreachable!("a HealContain's state");
    };
    if condition != *condition_state {
        // Redeployed before the new condition is recorded, as retail does.
        redeploy_occupants(list, ctx, container)?;
        let ModuleState::OpenContain {
            condition_state, ..
        } = &mut list.objects[container].modules[module].state
        else {
            unreachable!("a HealContain's state");
        };
        *condition_state = condition;
    }
    update_door(list, container, module);
    for rider in heal_riders(list, container) {
        let done = do_heal(list, ctx, container, rider, d.frames_for_full_heal)?;
        if done {
            exit_heal(list, ctx, container, module, rider, d)?;
        }
    }
    Ok(())
}

/// `HealContain::doHeal`: on the completion frame set the health to max;
/// before it, give it `maxHealth / framesForFullHeal`. The healing comes
/// from the pad (`m_sourceID` is its ID).
pub(super) fn do_heal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
    frames_for_full_heal: u32,
) -> io::Result<bool> {
    let o = &list.objects[rider];
    let done = ctx.frame.wrapping_sub(o.contained_by_frame) >= frames_for_full_heal;
    let max = crate::body::max_health(o);
    let amount = if done {
        max
    } else {
        max / frames_for_full_heal as f32
    };
    crate::body::attempt_healing(list, ctx, rider, amount, Some(container))?;
    Ok(done)
}

/// `OpenContain::onDie` of a `HealContain` (it adds no override): with an
/// applicable die mux, the riders take their share of damage, the base
/// `killRidersWhoAreNotFreeToExit` does nothing, and `removeAllContained`
/// puts each one back in the world at the pad, in entry order.
pub(crate) fn heal_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    d: &HealContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, container, &d.open.die_mux, info) {
        return Ok(());
    }
    if d.open.damage_percentage_to_units > 0.0 {
        let riders = heal_riders(list, container);
        process_damage_to_riders(
            list,
            ctx,
            container,
            &riders,
            d.open.damage_percentage_to_units,
            d.open.is_burned_death_to_units,
        )?;
    }
    for rider in heal_riders(list, container) {
        remove_heal_rider(list, ctx, container, rider)?;
    }
    Ok(())
}

/// `OpenContain::exitObjectViaDoor` of a `HealContain`: out of the list,
/// the door open for its time, then the object at the art's `ExitStart`
/// bone (or its position when the art is not loaded) and following the
/// path to `ExitEnd`. Several exit paths are not ported.
pub(super) fn exit_heal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &HealContainModuleData,
) -> io::Result<()> {
    remove_heal_rider(list, ctx, container, rider)?;
    let (door_open_time, exits) = (d.open.door_open_time, d.open.number_of_exit_paths);
    *door_close_countdown(list, container, module) = door_open_time;
    if door_open_time != 0 {
        let c = &mut list.objects[container].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_CLOSING")) | condition_bit("DOOR_1_OPENING");
    }
    if exits <= 0 {
        add_object_to_pathfind_map(list, ctx, rider);
        return Ok(());
    }
    if exits > 1 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a heal container's several exit paths are not ported",
        ));
    }
    leave_by_exit_path(list, ctx, container, rider, b"ExitStart", b"ExitEnd")
}

/// `OpenContain::removeFromContainViaIterator` of a `HealContain`: back in
/// the world at the pad's center and layer, then the rider's
/// `onRemovedFrom`. The base `onRemoving` is only the exit sound.
pub(super) fn remove_heal_rider(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if list.objects[rider].contained_by != Some(container) {
        return Ok(());
    }
    register_object(list, rider);
    add_object_to_pathfind_map(list, ctx, rider);
    let (position, layer) = (
        list.objects[container].position,
        list.objects[container].layer,
    );
    set_position(list, ctx, rider, position)?;
    set_layer(list, ctx, rider, layer)?;
    on_removed_from(list, ctx, rider);
    Ok(())
}
