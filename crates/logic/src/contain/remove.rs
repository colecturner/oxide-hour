// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Riders taken out: `removeFromContain`, `removeFromContainViaIterator`
//! with `TransportContain::onRemoving`, and where they land
//! (`scatterToNearbyPosition`) (OpenContain.cpp, TransportContain.cpp).

use super::*;

/// `Object::onDestroy`'s `removeFromContain`: a destroyed rider says
/// goodbye to its container. An activated `OverlordContain` forwards
/// unconditionally to the contain of its first rider.
pub(crate) fn remove_from_contain(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    // `OverlordContain::removeFromContain` forwards to the contain of its
    // first rider while redirecting.
    if let Some(module) = overlord_module(list, ctx, container) {
        if let Some((rider_container, _)) = redirected_contain(list, ctx, container, module) {
            return remove_from_contain(list, ctx, rider_container, rider);
        }
    }
    remove_from_contain_own(list, ctx, container, rider)
}

/// `TransportContain::removeFromContain` apart from an Overlord's
/// forwarding: the container's own list. A Helix's portable structure was
/// never on the list, so the Helix only forgets which object it carried.
pub(crate) fn remove_from_contain_own(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    // `HelixContain::removeFromContain`: its portable structure is not in
    // the contained list, so leaving only clears the Helix's designation.
    if let Some(module) = helix_module(list, ctx, container) {
        if kind_of!(
            &ctx.things.templates[list.objects[rider].template],
            "PORTABLE_STRUCTURE"
        ) && helix_portable_id(list, container, module) == Some(list.objects[rider].id)
        {
            set_helix_portable_id(list, container, module, None);
            return Ok(());
        }
    }
    if let Some((module, d)) = crate::parachute::parachute_module(list, ctx, container) {
        if crate::parachute::rider_of(list, container) == Some(rider) {
            crate::parachute::remove_from_contain(list, ctx, container, module, d, rider)?;
        }
        return Ok(());
    }
    if has_tunnel_contain(list, ctx, container) {
        return tunnel_on_removing(list, ctx, container, rider);
    }
    if let Some(module) = list.objects[container]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
    {
        if garrison(list, container, module)
            .contain
            .contained
            .contains(&rider)
        {
            remove_from_garrison(list, ctx, container, module, rider)?;
        }
        return Ok(());
    }
    if let Some(ModuleData::HealContain(_)) = contain_module_data(list, ctx, container) {
        return remove_heal_rider(list, ctx, container, rider);
    }
    // A bike's rider being destroyed as it comes off is no longer listed.
    let bike = (0..list.objects[container].modules.len()).find(|&m| {
        matches!(
            module_data(list, ctx, container, m),
            Some(ModuleData::RiderChangeContain(_))
        )
    });
    if let Some(module) = bike {
        if !overlord(list, container, module).contained.contains(&rider) {
            return Ok(());
        }
    }
    let Some((module, d)) = exit_transport_module(list, ctx, container) else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a rider leaving other than a plain transport is not ported",
        ));
    };
    if overlord(list, container, module).contained.contains(&rider) {
        remove_from_contain_via_iterator(list, ctx, container, module, rider, d)?;
    }
    Ok(())
}

/// `OpenContain::removeFromContainViaIterator` for a transport, then `TransportContain::onRemoving` and
/// `Object::onRemovedFrom`. No unit is exposed as it comes out. The
/// drawable's `LOADED` follows the list; the exit sounds are the client's.
pub(super) fn remove_from_contain_via_iterator(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &TransportContainModuleData,
) -> io::Result<()> {
    let things = ctx.things;
    let thing = &things.templates[list.objects[rider].template];
    let contain = overlord(list, container, module);
    contain.contained.retain(|&r| r != rider);
    if kind_of!(thing, "STEALTH_GARRISON") {
        contain.stealth_units_contained -= 1;
    }
    // addOrRemoveObjFromWorld, adding. `isEnclosingContainerFor` is asked
    // after the rider left the list (`reference/ea-OpenContain.cpp:643-662`),
    // so an Overlord no longer counts a rider that has become its first as
    // its unenclosed addon: a pilot that was second comes back into the
    // partition (sw12craft x5-oasis-2v2, 18891).
    if is_enclosing_container_for(list, container, module, rider) {
        add_obj_to_world(list, ctx, rider)?;
    }
    let (position, layer) = (
        list.objects[container].position,
        list.objects[container].layer,
    );
    set_position(list, ctx, rider, position)?;
    set_layer(list, ctx, rider, layer)?;

    // `doUnloadSound`, before `onRemoving`.
    open_contain_load_sound(list, ctx, container, module, false, true);
    // `RiderChangeContain::onRemoving` (reference/ea-RiderChangeContain.cpp:
    // 269-283) checks for a dead bike before it extends the transport: the
    // rider is destroyed and nothing of `TransportContain::onRemoving` runs,
    // so a dead bike's rider is not scattered. The transport part also waits
    // for the bike's payload to have been created.
    let transport_part = match module_data(list, ctx, container, module) {
        Some(ModuleData::RiderChangeContain(_)) => {
            !list.objects[container].effectively_dead
                && overlord(list, container, module).payload_created
        }
        _ => true,
    };
    if transport_part {
        // TransportContain::onRemoving, which begins with
        // `OpenContain::onRemoving`. HelixContain::onRemoving gives back the
        // regular weapon too.
        open_contain_on_removing(list, ctx, container, rider);
        clear_disabled(list, rider, DISABLED_HELD, ctx);
        if matches!(
            module_data(list, ctx, container, module),
            Some(ModuleData::HelixContain(_))
        ) {
            crate::weapon::set_weapon_bonus_condition(
                list,
                ctx,
                rider,
                WEAPONBONUSCONDITION_GARRISONED,
                false,
            )?;
        }
        if !d.exit_bone.is_empty() {
            let bones = pristine_bone_transforms(list, ctx, container, &d.exit_bone, 0, 1)?;
            if let Some(bone) = bones.first() {
                let transform = object_transform(list, container);
                let world = transform.bone_pos_to_world_retail(bone.translation());
                set_position(list, ctx, rider, world)?;
            }
        }
        if d.orient_like_container_on_exit {
            let angle = list.objects[container].orientation;
            set_orientation(list, ctx, rider, angle)?;
        }
        if d.keep_container_velocity_on_exit {
            take_velocity_of(list, ctx, container, rider, d.exit_pitch_rate);
        }
        let slots = get_transport_slot_count(list, ctx, rider);
        overlord(list, container, module).extra_slots_in_use -= slots - 1;
        // `getObject()->isAboveTerrain()`: `Object::calculateHeightAboveTerrain`
        // measures from the container's layer (reference/ea-Object.cpp:2775-2781),
        // so a transport parked on a bridge is not above it and its riders do
        // not fall (g6-airforce-6ffa: troop crawler 559 on a bridge at 6208).
        if crate::ai::height_above_terrain(list, ctx, container)? > 0.0 {
            if let Some(p) = physics_module(list, ctx, rider) {
                if let ModuleState::Physics(physics) = &mut list.objects[rider].modules[p].state {
                    physics.flags |= ALLOW_TO_FALL;
                }
            }
        }
        let ai = ai_module(list, rider);
        if d.go_aggressive_on_exit {
            if let Some(ai) = ai {
                if let ModuleState::Ai(state) = &mut list.objects[rider].modules[ai].state {
                    state.attitude = ATTITUDE_AGGRESSIVE;
                }
            }
        }
        if list.objects[container].effectively_dead {
            scatter_to_nearby_position(list, ctx, container, rider)?;
        }
        if d.reset_mood_check_time_on_exit {
            // AIUpdateInterface::wakeUpAndAttemptToTarget.
            if let Some(ai) = ai {
                let now = ctx.frame;
                if let ModuleState::Ai(state) = &mut list.objects[rider].modules[ai].state {
                    if state.is_idle() {
                        state.next_mood_check_time = now;
                        state.randomly_offset_mood_check = true;
                    }
                }
            }
        }
        let exit_not_busy = ctx.frame.wrapping_add(d.exit_delay);
        // `TransportContain::onRemoving` writes `m_frameExitNotBusy` for every
        // exit, but a bike's copy holds `m_scuttledOnFrame` instead and
        // `RiderChangeContain::isExitBusy` never reads it; keep the scuttle
        // frame intact while a replacement rider is being taken on.
        if !overlord(list, container, module).containing {
            overlord(list, container, module).frame_exit_not_busy = exit_not_busy;
        }
        if d.armed_riders_upgrade_weapon_set {
            let_riders_upgrade_weapon_set(list, ctx, container, module);
        }
        transfer_combat_bike_weapon_timer(list, ctx, container, rider, false);
    }
    if let Some(ModuleData::RiderChangeContain(rider_change)) =
        module_data(list, ctx, container, module)
    {
        rider_change_on_removing(list, ctx, container, module, rider, rider_change)?;
    }

    on_removed_from(list, ctx, rider);
    Ok(())
}

/// An object leaving another in motion, where both have physics
/// (`TransportContain::onRemoving` and `QueueProductionExitUpdate`): its
/// motive force takes on the other's speed, with a pitch for its center of
/// mass.
pub(crate) fn take_velocity_of(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    pitch_rate: f32,
) {
    let (Some(parent), Some(child)) = (
        physics_module(list, ctx, container),
        physics_module(list, ctx, rider),
    ) else {
        return;
    };
    let ModuleState::Physics(parent) = &list.objects[container].modules[parent].state else {
        unreachable!("a physics module");
    };
    let velocity = parent.vel;
    let ModuleState::Physics(physics) = &list.objects[rider].modules[child].state else {
        unreachable!("a physics module");
    };
    let (yaw, roll) = (physics.yaw_rate, physics.roll_rate);
    // `child->getMass()`, which adds what the rider itself contains.
    let mass = crate::physics::get_mass(list, ctx, rider);
    let force = velocity.map(|v| v * mass);
    apply_motive_force(list, ctx, rider, child, force);
    let Some(ModuleData::PhysicsBehavior(data)) = module_data(list, ctx, rider, child) else {
        unreachable!("a physics module");
    };
    let pitch = data.center_of_mass_offset * pitch_rate;
    set_pitch_yaw_roll_rates(list, rider, child, [pitch, yaw, roll]);
}

/// `OpenContain::scatterToNearbyPosition`: the rider faces a random way
/// and walks there from the container's center, ignoring the container,
/// or without an AI is put there at once.
pub(super) fn scatter_to_nearby_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    let angle = ctx.random.real_f32(0.0, std::f32::consts::TAU);
    let min_radius = bounding_circle_radius(&list.objects[container].geometry);
    let max_radius = min_radius + min_radius / 2.0;
    let center = list.objects[container].position;
    let dist = ctx.random.real_f32(min_radius, max_radius);
    let (x, y) = (
        oxide_hour_core::fast_math::x87_mul_ext(
            dist,
            oxide_hour_core::fast_math::x87_sin_cos_ext(angle).1,
        ) + center[0],
        oxide_hour_core::fast_math::x87_mul_ext(
            dist,
            oxide_hour_core::fast_math::x87_sin_cos_ext(angle).0,
        ) + center[1],
    );
    let z = layer_height(list, ctx, x, y, list.objects[container].layer)?;
    set_orientation(list, ctx, rider, angle)?;
    let Some(ai) = ai_module(list, rider) else {
        return set_position(list, ctx, rider, [x, y, z]);
    };
    set_position(list, ctx, rider, center)?;
    let id = list.objects[container].id;
    if let ModuleState::Ai(state) = &mut list.objects[rider].modules[ai].state {
        state.ignore_obstacle = id;
    }
    ai_move_to_position(list, ctx, rider, ai, [x, y, z], CommandSource::Ai)
}
