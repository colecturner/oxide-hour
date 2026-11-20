// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! What a container is and allows: `isValidContainerFor`,
//! `isEnclosingContainerFor`, `getContainMax`, the pips the client shows and
//! `Object::getTransportSlotCount` (OpenContain.cpp, Object.cpp).

use super::*;

/// `isValidContainerFor` with the capacity checked, while an overlord is
/// not redirecting (it holds nothing yet): `TransportContain`'s, then
/// `OpenContain`'s. A bike (`RiderChangeContain`'s) ignores its capacity,
/// as its new rider would put out the old, and takes only its riders
/// (and those like them); it is not being scuttled, which only a rider
/// leaving starts. The rider must be of an allowed kind and none
/// forbidden, of a relationship the container lets in, of the same
/// controlling player, transportable, and fit in the free slots. A chute,
/// a special zero-slot container, stands for its rider.
#[allow(clippy::too_many_arguments)]
pub(super) fn is_valid_container_for(
    list: &ObjectList,
    container: usize,
    module: usize,
    rider: usize,
    data: &TransportContainModuleData,
    kind: Kind<'_>,
    ctx: &NewObjectContext<'_>,
    check_capacity: bool,
) -> bool {
    // `HelixContain::isValidContainerFor`: a portable structure is valid as
    // the Helix's rider while it carries none, before the transport's
    // kinds, player and slots are asked.
    if matches!(
        module_data(list, ctx, container, module),
        Some(ModuleData::HelixContain(_))
    ) && kind_of!(
        &ctx.things.templates[list.objects[rider].template],
        "PORTABLE_STRUCTURE"
    ) && helix_portable_id(list, container, module).is_none()
    {
        return true;
    }
    // A "fake" container is judged by what is inside it: a paratrooper, not
    // his chute.
    let rider = crate::parachute::rider_of(list, rider).unwrap_or(rider);
    let rider_template = list.objects[rider].template;
    if !crate::parachute::open_is_valid(list, ctx, container, rider, &data.open) {
        return false;
    }
    if controlling_player(list, ctx, rider) != controlling_player(list, ctx, container) {
        return false;
    }
    let slots = get_transport_slot_count(list, ctx, rider);
    if slots == 0 {
        return false;
    }
    if let Kind::RiderChange(d) = kind {
        // "Scuttled... too late!" (`RiderChangeContain::isValidContainerFor`):
        // once a rider has left, `m_scuttledOnFrame` (the bike's copy of
        // the exit-busy frame) turns every new rider away.
        if let ModuleState::Overlord(contain) | ModuleState::Transport(contain) =
            &list.objects[container].modules[module].state
        {
            if contain.frame_exit_not_busy != 0 {
                return false;
            }
        }
        return rider_info(ctx, d, rider_template).is_some();
    }
    if !check_capacity {
        return true;
    }
    let (ModuleState::Overlord(contain) | ModuleState::Transport(contain)) =
        &list.objects[container].modules[module].state
    else {
        return false;
    };
    contain.extra_slots_in_use + contain.contained.len() as i32 + slots <= data.slot_capacity
}

/// `RiderChangeContain`'s first rider entry whose template exists and is
/// like the rider's (`ThingTemplate::isEquivalentTo`).
pub(super) fn rider_info<'d>(
    ctx: &NewObjectContext<'_>,
    data: &'d RiderChangeContainModuleData,
    template: usize,
) -> Option<&'d RiderInfo> {
    data.riders.iter().find(|info| {
        ctx.things
            .find_index(&info.template_name)
            .is_some_and(|t| is_equivalent_to(ctx, t, template))
    })
}

/// `ThingTemplate::isEquivalentTo`: the same template or final override
/// (a map.ini override and what it overrides), one reskinned from the
/// other or both from the same, or one a build variation of the other.
pub(crate) fn is_equivalent_to(ctx: &NewObjectContext<'_>, a: usize, b: usize) -> bool {
    if a == b {
        return true;
    }
    let things = ctx.things;
    // One template and a map.ini override of it share their final
    // override: a command button made before the map's overrides still
    // builds the overridden template.
    if things.resolve(a) == things.resolve(b) {
        return true;
    }
    let (ta, tb) = (&things.templates[a], &things.templates[b]);
    let from = |t: &iron_dunes_data::thing::ThingTemplate| {
        t.reskinned_from
            .as_deref()
            .and_then(|n| things.find_index(n))
    };
    let (fa, fb) = (from(ta), from(tb));
    if fa == Some(b) || fb == Some(a) || (fa.is_some() && fa == fb) {
        return true;
    }
    ta.build_variations
        .iter()
        .any(|v| v.eq_ignore_ascii_case(&tb.name))
        || tb
            .build_variations
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&ta.name))
}

/// `isEnclosingContainerFor` of whatever contains the rider: a garrison as
/// its data says, never a parachute; an overlord's first rider and a
/// helix's portable structure ride on top; the rest enclose all.
pub(crate) fn encloses(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> bool {
    if list.objects[container].modules.iter().any(|m| {
        matches!(&m.state, ModuleState::Transport(contain)
            if contain.portable_structure_id == Some(list.objects[rider].id))
    }) {
        return false;
    }
    match contain_module_data(list, ctx, container) {
        Some(ModuleData::GarrisonContain(d)) => d.is_enclosing_container,
        Some(ModuleData::ParachuteContain(_)) => false,
        Some(ModuleData::OverlordContain(_)) => {
            let first = list.objects[container]
                .modules
                .iter()
                .find_map(|m| match &m.state {
                    ModuleState::Overlord(contain) => contain.contained.first().copied(),
                    _ => None,
                });
            first != Some(rider)
        }
        _ => true,
    }
}

/// `isEnclosingContainerFor`: an overlord's first rider and a helix's
/// portable structure ride on top, a transport encloses all.
pub(super) fn is_enclosing_container_for(
    list: &ObjectList,
    container: usize,
    module: usize,
    rider: usize,
) -> bool {
    match &list.objects[container].modules[module].state {
        ModuleState::Overlord(contain) => contain.contained.first() != Some(&rider),
        ModuleState::Transport(contain) => {
            contain.portable_structure_id != Some(list.objects[rider].id)
        }
        // `ParachuteContain::isEnclosingContainerFor`.
        ModuleState::ParachuteContain(_) => false,
        _ => true,
    }
}

/// `ContainModuleInterface::isGarrisonable` and `getContainMax` for a
/// client: the object's `GarrisonContain` capacity, `None` when its contain
/// is not a garrison. A client query; the logic never calls it.
pub fn garrison_contain_max(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<i32> {
    match contain_module_data(list, ctx, object)? {
        ModuleData::GarrisonContain(d) => Some(d.open.contain_max),
        _ => None,
    }
}

/// `ContainModuleInterface::getContainMax` for a client (how many exit
/// slots a transport's bar shows), 0 without a contain and `None` for a
/// kind of contain not named yet. A client query; the logic never calls
/// it.
pub fn client_contain_max(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<i32> {
    get_contain_max(list, ctx, object).ok()
}

/// A garrison's riders in its `m_containList` order (what
/// `iterateContained` walks), for a client; `None` when the object's
/// contain is not a garrison.
pub fn garrison_riders(list: &ObjectList, object: usize) -> Option<Vec<usize>> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            _ => None,
        })
}

/// Whether `object` rides in a container that encloses it: hidden and out
/// of the world (`OpenContain::addOrRemoveObjFromWorld`), which a client
/// takes as `Drawable::updateHiddenStatus` deselecting it. A client
/// query; the logic never calls it.
pub fn is_enclosed_rider(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let Some(container) = list.objects[object].contained_by else {
        return false;
    };
    match contain_module_index(list, ctx, container) {
        Some(module) => is_enclosing_container_for(list, container, module, object),
        None => true,
    }
}

/// `getContainedItemsList` of the container's module, as the world
/// removal walks it. An activated overlord redirects to its first rider's
/// contain when that rider has one, as the original does. A tunnel keeps
/// its riders on the shared tracker, not in a module list.
pub(super) fn contained_for_world(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Vec<usize> {
    for module in &list.objects[container].modules {
        match &module.state {
            ModuleState::Transport(contain) => return contain.contained.clone(),
            ModuleState::Overlord(contain) => {
                if contain.redirection_activated {
                    if let Some(&first) = contain.contained.first() {
                        if contain_module_data(list, ctx, first).is_some() {
                            return contained_for_world(list, ctx, first);
                        }
                    }
                }
                return contain.contained.clone();
            }
            ModuleState::Garrison(state) => return state.contain.contained.clone(),
            ModuleState::ParachuteContain(parachute) => {
                return parachute.rider.into_iter().collect()
            }
            _ => {}
        }
    }
    Vec::new()
}

/// `OpenContain::addOrRemoveObjFromWorld`, removing: the rider leaves the
/// partition and the pathfinder's map (`removeUnitFromPathfindMap`: a
/// unit's position and goal; the original only warns about a structure, a
/// wall walker or a fence). Then every contained object its container
/// does not enclose, such as the rider of a parachute, leaves too. The
/// rider first leaves its AI group, which is destroyed if it was the last
/// member (`OpenContain.cpp:253-254`). This port keeps no ghost objects, so
/// a structure leaves the partition like anything else.
pub(super) fn remove_obj_from_world(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    rider: usize,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[rider].template];
    let contained = contained_for_world(list, ctx, rider);
    list.leave_ai_group(rider);
    unregister_object(list, rider);
    if !kind_of!(thing, "MINE")
        && !kind_of!(thing, "PROJECTILE")
        && !kind_of!(thing, "BRIDGE_TOWER")
        && !kind_of!(thing, "BLAST_CRATER")
    {
        remove_unit_from_pathfind_map(list, ctx, rider)?;
    }
    for item in contained {
        if !encloses(list, ctx, rider, item) {
            remove_obj_from_world(list, ctx, item)?;
        }
    }
    Ok(())
}

/// `OpenContain::addOrRemoveObjFromWorld`, adding: the rider returns to
/// the partition and the pathfinder's map, then every contained object
/// its container does not enclose, such as the rider of a parachute,
/// comes back with it. A new rider is in no group.
pub(super) fn add_obj_to_world(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    rider: usize,
) -> io::Result<()> {
    let contained = contained_for_world(list, ctx, rider);
    register_object(list, rider);
    add_object_to_pathfind_map(list, ctx, rider);
    for item in contained {
        if !encloses(list, ctx, rider, item) {
            add_obj_to_world(list, ctx, item)?;
        }
    }
    Ok(())
}

/// `Object::getTransportSlotCount`: a chute counts as what it holds.
pub(crate) fn get_transport_slot_count(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> i32 {
    let o = &list.objects[object];
    if o.modules
        .iter()
        .any(|m| matches!(m.state, ModuleState::ParachuteContain(_)))
    {
        return crate::parachute::rider_of(list, object)
            .map_or(0, |rider| get_transport_slot_count(list, ctx, rider));
    }
    i32::from(ctx.things.templates[o.template].transport_slot_count)
}

/// `getContainMax`, by the kind of container; those not entered yet are named.
pub(crate) fn get_contain_max(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> io::Result<i32> {
    let Some((module, data)) = enterable(list, ctx, container)? else {
        return Ok(0);
    };
    Ok(match data {
        ModuleData::TransportContain(d) => d.slot_capacity,
        ModuleData::InternetHackContain(d) => d.transport.slot_capacity,
        ModuleData::RiderChangeContain(d) => d.transport.slot_capacity,
        ModuleData::GarrisonContain(d) => d.open.contain_max,
        ModuleData::HealContain(d) => d.open.contain_max,
        ModuleData::OverlordContain(d) => {
            // `OverlordContain::getContainMax` forwards to the contain of its
            // first rider while redirecting.
            if let Some((rider, _)) = redirected_contain(list, ctx, container, module) {
                return get_contain_max(list, ctx, rider);
            }
            d.transport.slot_capacity
        }
        ModuleData::HelixContain(d) => d.transport.slot_capacity,
        ModuleData::TunnelContain(_) | ModuleData::CaveContain(_) => ctx.max_tunnel_capacity,
        // `OpenContain::getContainMax`.
        ModuleData::ParachuteContain(d) => d.open.contain_max,
        _ => return Err(not_enterable("this kind of container")),
    })
}

/// `getContainerPipsToShow` and the infantry among
/// `getContainedItemsList`, for `Drawable::drawContained`: the slots, those
/// in use (`getContainCount` plus `getExtraSlotsInUse`) and the infantry
/// riders. None where the original returns false: a bike, a Helix without
/// `ShouldDrawPips`, an Overlord not redirecting to a rider's contain, and
/// a kind of container whose maximum is not ported. Only reads.
pub(crate) fn container_pips(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Option<(i32, i32, usize)> {
    let (module, data) = enterable(list, ctx, container).ok()??;
    match data {
        ModuleData::RiderChangeContain(_) => return None,
        ModuleData::HelixContain(d) if !d.draw_pips => return None,
        ModuleData::OverlordContain(_) => {
            let (rider, _) = redirected_contain(list, ctx, container, module)?;
            return container_pips(list, ctx, rider);
        }
        _ => {}
    }
    let total = get_contain_max(list, ctx, container).ok()?;
    let extra = match &list.objects[container].modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.extra_slots_in_use
        }
        _ => 0,
    };
    let full = contain_count(list, ctx, container) as i32 + extra;
    // `getContainedItemsList`: a Helix's portable structure is not on it.
    let riders = if has_tunnel_contain(list, ctx, container) {
        tunnel_system(list, ctx, container).map_or_else(Vec::new, |t| t.contained.clone())
    } else {
        match &list.objects[container].modules[module].state {
            ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
                contain.contained.clone()
            }
            ModuleState::Garrison(state) => state.contain.contained.clone(),
            _ => contained_by_riders(list, container),
        }
    };
    let infantry = riders
        .iter()
        .filter(|&&r| kind_of!(&ctx.things.templates[list.objects[r].template], "INFANTRY"))
        .count();
    Some((total, full, infantry))
}
