// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A container dying or taking damage: `OpenContain::onDie` and its
//! overrides, and `processDamageToContained` (OpenContain.cpp,
//! GarrisonContain.cpp, RiderChangeContain.cpp).

use super::*;

/// `OpenContain::onDie` for a plain `TransportContain`: its riders take
/// their share of damage, those who could not get out are killed, and
/// the rest come out.
pub(crate) fn transport_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &TransportContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    // `HelixContain::onDie`: the portable structure it carries dies before
    // the base `TransportContain::onDie`, which checks the die mux.
    if let Some(portable) = helix_portable_structure(list, container) {
        kill(list, ctx, portable)?;
    }
    if !is_die_applicable(list, container, &d.open.die_mux, info) {
        return Ok(());
    }
    if d.open.damage_percentage_to_units > 0.0 {
        process_damage_to_contained(list, ctx, container, module, d)?;
    }
    // TransportContain::killRidersWhoAreNotFreeToExit.
    for rider in overlord(list, container, module).contained.clone() {
        if list.objects[rider].contained_by != Some(container)
            || is_specific_rider_free_to_exit(list, ctx, container, rider)?
        {
            continue;
        }
        if d.destroy_riders_who_are_not_free_to_exit {
            destroy_object(list, ctx, rider)?;
        } else {
            kill(list, ctx, rider)?;
        }
    }
    // removeAllContained.
    while let Some(&rider) = overlord(list, container, module).contained.first() {
        remove_from_contain_via_iterator(list, ctx, container, module, rider, d)?;
    }
    Ok(())
}

/// `OpenContain::onDie` of a `GarrisonContain`: its riders take their share
/// of damage, `killRidersWhoAreNotFreeToExit` is the base empty one, and
/// `GarrisonContain::removeAllContained` empties it (without exposing
/// stealth riders) after validating its rally point, each one leaving as
/// `onRemoving` says.
pub(crate) fn garrison_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &GarrisonContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, container, &d.open.die_mux, info) {
        return Ok(());
    }
    if d.open.damage_percentage_to_units > 0.0 {
        process_damage_to_contained_by(
            list,
            ctx,
            container,
            module,
            d.open.damage_percentage_to_units,
            d.open.is_burned_death_to_units,
        )?;
    }
    if !garrison(list, container, module)
        .contain
        .contained
        .is_empty()
    {
        validate_rally_point(list, ctx, container, module)?;
    }
    while let Some(&rider) = garrison(list, container, module).contain.contained.first() {
        remove_from_contain(list, ctx, container, rider)?;
    }
    // GarrisonContain::removeAllContained recalcs after the base removal.
    recalc_apparent_controlling_player(list, ctx, container, module)?;
    Ok(())
}

/// `OpenContain::onDie` of a bike (`RiderChangeContain`): as a transport's
/// (`killRidersWhoAreNotFreeToExit` is the transport's), but each rider
/// coming off is destroyed by `RiderChangeContain::onRemoving`, as the bike
/// is dead, before the rest of the transport's leaving.
pub(crate) fn rider_change_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bike: usize,
    module: usize,
    d: &RiderChangeContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    let t = &d.transport;
    if !is_die_applicable(list, bike, &t.open.die_mux, info) {
        return Ok(());
    }
    if t.open.damage_percentage_to_units > 0.0 {
        process_damage_to_contained(list, ctx, bike, module, t)?;
    }
    for rider in overlord(list, bike, module).contained.clone() {
        if list.objects[rider].contained_by != Some(bike)
            || is_specific_rider_free_to_exit(list, ctx, bike, rider)?
        {
            continue;
        }
        if t.destroy_riders_who_are_not_free_to_exit {
            destroy_object(list, ctx, rider)?;
        } else {
            kill(list, ctx, rider)?;
        }
    }
    // removeAllContained, each by OpenContain::removeFromContainViaIterator.
    while let Some(&rider) = overlord(list, bike, module).contained.first() {
        let thing = &ctx.things.templates[list.objects[rider].template];
        let stealthy = kind_of!(thing, "STEALTH_GARRISON");
        let contain = overlord(list, bike, module);
        contain.contained.retain(|&r| r != rider);
        if stealthy {
            contain.stealth_units_contained -= 1;
        }
        // Asked after the rider left the list, as the original does.
        if is_enclosing_container_for(list, bike, module, rider) {
            register_object(list, rider);
            add_object_to_pathfind_map(list, ctx, rider);
            let position = list.objects[bike].position;
            set_position(list, ctx, rider, position)?;
        }
        let layer = list.objects[bike].layer;
        set_layer(list, ctx, rider, layer)?;
        if !list.objects[bike].effectively_dead {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a rider leaving a living bike is not ported",
            ));
        }
        destroy_object(list, ctx, rider)?;
        on_removed_from(list, ctx, rider);
    }
    Ok(())
}

/// `OpenContain::processDamageToContained`, on a copy of the riders as
/// they may leave as they are hurt: a share of each one's greatest health
/// from the container, unresistable, then death if the share is all of it.
pub(super) fn process_damage_to_contained(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    d: &TransportContainModuleData,
) -> io::Result<()> {
    process_damage_to_contained_by(
        list,
        ctx,
        container,
        module,
        d.open.damage_percentage_to_units,
        d.open.is_burned_death_to_units,
    )
}

/// `processDamageToContained` of a share named by the caller, for any
/// container whose `getContainedItemsList` holds riders: a transport, an
/// Internet Center, a bike, a helix, an overlord (which passes the question
/// on to its first rider's contain when redirecting), a garrison, a plain
/// `OpenContain` or `MobNexusContain`, a heal pad or a tunnel or cave. An
/// empty container hurts nobody.
pub(crate) fn process_damage_to_contained_of(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    percent: f32,
) -> io::Result<()> {
    let Some(module) = contain_module_index(list, ctx, container) else {
        return Ok(());
    };
    let Some(data) = module_data(list, ctx, container, module) else {
        return Ok(());
    };
    let burned = open_contain_data(data).is_none_or(|open| open.is_burned_death_to_units);
    let riders = damage_to_contained_riders(list, ctx, container, module);
    process_damage_to_riders(list, ctx, container, &riders, percent, burned)
}

/// `getContainedItemsList` of the container: an overlord redirecting answers
/// with its first rider's contain; a plain `OpenContain` or
/// `MobNexusContain` and a heal pad answer with the objects naming the
/// container as theirs; a tunnel's or cave's are its tracker's.
pub(super) fn damage_to_contained_riders(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) -> Vec<usize> {
    let Some(data) = module_data(list, ctx, container, module) else {
        return Vec::new();
    };
    if matches!(
        data,
        ModuleData::OpenContain(_) | ModuleData::MobNexusContain(_)
    ) {
        return contained_by_riders(list, container);
    }
    if matches!(data, ModuleData::OverlordContain(_)) {
        if let ModuleState::Overlord(contain) = &list.objects[container].modules[module].state {
            if contain.redirection_activated {
                if let Some(&rider) = contain.contained.first() {
                    if let Some(inner) = contain_module_index(list, ctx, rider) {
                        return damage_to_contained_riders(list, ctx, rider, inner);
                    }
                }
            }
        }
    }
    match &list.objects[container].modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.contained.clone()
        }
        ModuleState::Garrison(state) => state.contain.contained.clone(),
        ModuleState::ParachuteContain(p) => p.rider.into_iter().collect(),
        ModuleState::OpenContain { .. } | ModuleState::Cave(_) => match data {
            ModuleData::HealContain(_) => heal_riders(list, container),
            ModuleData::TunnelContain(_) | ModuleData::CaveContain(_) => {
                tunnel_system(list, ctx, container)
                    .map(|tunnels| tunnels.contained.clone())
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

pub(super) fn process_damage_to_contained_by(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    percent: f32,
    burned: bool,
) -> io::Result<()> {
    let riders = open_contain(list, container, module).contained.clone();
    process_damage_to_riders(list, ctx, container, &riders, percent, burned)
}

/// `processDamageToContained` for the riders of a container whose list is
/// not kept in a transport state (those derived from `contained_by`).
pub(super) fn process_damage_to_riders(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    riders: &[usize],
    percent: f32,
    burned: bool,
) -> io::Result<()> {
    let death = if burned { "BURNED" } else { "NORMAL" };
    for &rider in riders {
        let info = DamageInfo {
            damage_type: DAMAGE_TYPE_NAMES
                .iter()
                .position(|n| *n == "UNRESISTABLE")
                .expect("a damage type"),
            death_type: DEATH_NAMES
                .iter()
                .position(|n| *n == death)
                .expect("a death type"),
            source: Some(container),
            amount: crate::body::max_health(&list.objects[rider]) * percent,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, rider, &info)?;
        if !list.objects[rider].effectively_dead && percent == 1.0 {
            kill(list, ctx, rider)?;
        }
    }
    Ok(())
}
