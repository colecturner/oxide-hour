// Based on EA's ScriptActions.cpp and DeliverPayloadAIUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ScriptActions::doCreateReinforcements`: a team made at its origin
//! waypoint, in a transport if it has one, sent to a waypoint.

use crate::ai::deliver::deliver_payload;
use crate::ai::evacuate::ai_move_to_and_evacuate;
use crate::ai::group::group_move_to_position;
use crate::ai::moving::ai_move_to_position;
use crate::contain::{
    add_entering, get_contain_max, get_transport_slot_count, has_contain, is_equivalent_to,
    is_valid_for_entering,
};
use crate::game_logic::is_kind_of;
use crate::module::{CommandSource, ModuleState, LOCOMOTORSET_NORMAL};
use crate::object::{new_object, set_orientation, set_position, NewObjectContext, ObjectList};
use crate::pathfind::ai_module;
use crate::spawn::choose_locomotor_set;
use crate::terrain::ground_height;
use crate::upgrade::module_data;
use iron_dunes_data::module::{DeliverPayloadAiUpdateModuleData, ModuleData};
use iron_dunes_data::ocl::DeliverPayloadData;
use std::io;

/// `DISABLED_HELD`.
const DISABLED_HELD: u32 = 1 << 3;

fn location(ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<[f32; 3]> {
    let terrain = ctx.terrain?;
    terrain
        .waypoints
        .iter()
        .find(|waypoint| waypoint.name == name)
        .map(|waypoint| waypoint.location)
}

/// The transport's `DeliverPayloadAIUpdate`, and its module, if it has one.
fn delivery<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<(usize, &'a DeliverPayloadAiUpdateModuleData)> {
    let module = ai_module(list, object)?;
    match module_data(list, ctx, object, module) {
        Some(ModuleData::DeliverPayloadAiUpdate(data)) => Some((module, data)),
        _ => None,
    }
}

/// `new object`, `setPosition` and `setOrientation(0)`.
fn make_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: usize,
    team: usize,
    position: [f32; 3],
) -> io::Result<usize> {
    let made = new_object(list, ctx, template, Some(team), 0)?;
    set_position(list, ctx, made, position)?;
    set_orientation(list, ctx, made, 0.0)?;
    Ok(made)
}

/// `isEnclosingContainerFor`: an overlord's first rider rides on top, a
/// garrison answers as its data says, a parachute never encloses, and the
/// rest enclose all. (`contain::encloses` does not see an overlord's list.)
fn encloses(list: &ObjectList, ctx: &NewObjectContext<'_>, container: usize, rider: usize) -> bool {
    let first = list.objects[container]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Overlord(contain) => Some(contain.contained.first().copied()),
            _ => None,
        });
    if let Some(first) = first {
        return first != Some(rider);
    }
    match crate::contain::contain_module_data(list, ctx, container) {
        Some(ModuleData::GarrisonContain(data)) => data.is_enclosing_container,
        Some(ModuleData::ParachuteContain(_)) => false,
        _ => true,
    }
}

/// `ThingFactory->newObject(putInContainerTemplate)`, `setPosition`, and then
/// `container->getContain()->isValidContainerFor` before
/// `container->getContain()->addToContain`. A container that cannot take the
/// unit is left empty in the world, as in the original, and the unit boards
/// the transport itself. A parachute keeps its own contain path; another
/// contain module is entered through the shared dispatch, as the original's
/// virtual `addToContain` does. The original fills the container before the
/// transport takes it. The port boards the empty container first; it is put
/// back at its pre-board position while it is filled, and a non-enclosed
/// rider it takes on then leaves the world as boarding the already-filled
/// container would have made it, so the rider is deployed and
/// `onContainedBy` sees the same position as the original.
fn put_in_container(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: usize,
    team: usize,
    position: [f32; 3],
    rider: usize,
    transport: usize,
) -> io::Result<Option<usize>> {
    let container = new_object(list, ctx, template, Some(team), 0)?;
    set_position(list, ctx, container, position)?;
    if let Some((module, data)) = crate::parachute::parachute_module(list, ctx, container) {
        if !crate::parachute::is_valid_container_for(list, ctx, container, module, rider, data) {
            return Ok(None);
        }
        crate::parachute::add_to_contain(list, ctx, container, module, rider)?;
        return Ok(Some(container));
    }
    if has_contain(list, ctx, container)
        && is_valid_for_entering(list, ctx, container, rider, true)?
    {
        let container_position = list.objects[container].position;
        // A container the constructor already filled (an overlord payload)
        // boards the transport first; `remove_obj_from_world` takes its
        // non-enclosed riders out of the world with it.
        crate::contain::add_entering(list, ctx, transport, container)?;
        // The transport's redeploy moved the empty container. Put it back
        // where the original filled it, so the rider is redeployed there.
        let carried_position = list.objects[container].position;
        set_position(list, ctx, container, container_position)?;
        crate::contain::add_entering(list, ctx, container, rider)?;
        // The rider added after boarding would have been taken out with the
        // container had the container been filled first: an overlord's first
        // rider rides on top and is not enclosed. The removal only happens
        // when the transport encloses the container.
        if encloses(list, ctx, transport, container) && !encloses(list, ctx, container, rider) {
            crate::partition::unregister_object(list, rider);
            crate::pathfind::remove_unit_from_pathfind_map(list, ctx, rider)?;
        }
        set_position(list, ctx, container, carried_position)?;
        return Ok(Some(container));
    }
    Ok(None)
}

/// `doCreateReinforcements`. With no such waypoint or prototype, nothing. The
/// members stand in rows at the origin. A team that starts full loads into
/// the transports among them, not the one that brings them.
pub fn do_create_reinforcements(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team_name: &[u8],
    waypoint: &[u8],
) -> io::Result<()> {
    let Some(destination) = location(ctx, waypoint) else {
        return Ok(());
    };
    let Some(proto) = ctx.teams.find_team_prototype(team_name, ctx.name_keys) else {
        return Ok(());
    };
    let info = ctx.teams.prototypes[proto].template.clone();
    let mut origin = destination;
    let mut need_to_move = false;
    if let Some(start) = location(ctx, &info.start_reinforce_waypoint) {
        origin = start;
        need_to_move = origin[0] != destination[0] || origin[1] != destination[1];
    }
    let Some(team) = crate::ai_team::create_inactive_team(list, ctx, team_name)? else {
        return Ok(());
    };
    let transport_template = ctx.things.find_index(&info.transport_unit_type);
    let mut transport = None;
    if let Some(template) = transport_template {
        transport = Some(make_at(list, ctx, template, team, origin)?);
    }
    let first_transport = transport;
    let delivered = first_transport.and_then(|made| delivery(list, ctx, made));
    let put_in_container_template = delivered
        .map(|(_, data)| data.put_in_container_name.as_slice())
        .filter(|name| !name.is_empty())
        .and_then(|name| ctx.things.find_index(name));
    for unit in &info.units_info {
        let Some(template) = ctx.things.find_index(&unit.unit_thing_name) else {
            continue;
        };
        let mut pos = origin;
        let mut radius = None;
        for j in 0..unit.max_units {
            let made = new_object(list, ctx, template, Some(team), 0)?;
            let major = list.objects[made].geometry.major_radius;
            pos[0] = (f64::from(origin[0]) + 2.25 * f64::from(j) * f64::from(major)) as f32;
            pos[2] = ground_height(ctx.terrain, pos[0], pos[1]);
            set_position(list, ctx, made, pos)?;
            set_orientation(list, ctx, made, 0.0)?;
            radius = Some(major);
        }
        if let Some(major) = radius {
            pos[1] += 2.0 * major;
        }
        origin[1] = pos[1];
    }
    origin = destination;
    if info.team_starts_full {
        // The team loads into its own transports, not the one just made.
        let mut units = Vec::new();
        let mut transports = Vec::new();
        for &member in &ctx.teams.teams[team].members {
            if Some(member) == first_transport {
                continue;
            }
            let thing = &ctx.things.templates[list.objects[member].template];
            if is_kind_of(thing, "TRANSPORT") {
                if has_contain(list, ctx, member) {
                    transports.push((member, get_contain_max(list, ctx, member)?));
                }
            } else {
                // No slots means it fits nowhere: a size nothing has room for.
                let slots = get_transport_slot_count(list, ctx, member);
                units.push((member, if slots == 0 { 0x007f_ffff } else { slots }));
            }
        }
        for (unit, carrier) in crate::partition_solver::solve(&units, &transports) {
            add_entering(list, ctx, carrier, unit)?;
        }
    }
    let mut transport_count = 1.0f32;
    if let Some(first) = first_transport.filter(|&made| has_contain(list, ctx, made)) {
        let mut current = first;
        for member in ctx.teams.teams[team].members.clone() {
            let (member_template, current_template) = (
                list.objects[member].template,
                list.objects[current].template,
            );
            if is_equivalent_to(ctx, member_template, current_template)
                || list.objects[member].contained_by.is_some()
            {
                continue;
            }
            let mut pos = origin;
            pos[0] += transport_count * list.objects[current].geometry.major_radius;
            pos[2] = ground_height(ctx.terrain, pos[0], pos[1]);
            if !is_valid_for_entering(list, ctx, current, member, false)? {
                continue;
            }
            if !is_valid_for_entering(list, ctx, current, member, true)? {
                // Full: another is made, here, at the destination.
                let template = transport_template.expect("a first transport has its template");
                current = make_at(list, ctx, template, team, pos)?;
                transport_count += 1.0;
            }
            let mut rider = member;
            if let Some(template) = put_in_container_template {
                if let Some(container) =
                    put_in_container(list, ctx, template, team, pos, member, current)?
                {
                    rider = container;
                }
            }
            // A non-parachute container was carried while it was still empty.
            if list.objects[rider].contained_by.is_none() {
                add_entering(list, ctx, current, rider)?;
            }
        }
        transport = Some(current);
    }
    let Some(transport) = transport else {
        ctx.teams.teams[team].set_active();
        if need_to_move {
            // `doCreateReinforcements` creates a group and calls
            // `groupMoveToPosition`, which recomputes a dirty group's speed
            // (`reference/.../ScriptActions.cpp:783-791`,
            // `reference/.../AIGroup.cpp:1552-1580`).
            let group = list.create_team_ai_group(ctx, team);
            let members = list.ai_group_members(group);
            group_move_to_position(list, ctx, &members, destination, CommandSource::Script)?;
            list.recompute_ai_group_speed(ctx, group);
        }
        return Ok(());
    };
    let transport_template = list.objects[transport].template;
    for member in ctx.teams.teams[team].members.clone() {
        let module = ai_module(list, member);
        if is_equivalent_to(ctx, list.objects[member].template, transport_template) {
            if let Some((delivering, data)) = delivered {
                // The original's own: always the first transport that delivers.
                let payload = DeliverPayloadData {
                    drop_offset: data.drop_offset,
                    drop_variance: data.drop_variance,
                    dist_to_target: data.max_distance_to_target,
                    max_attempts: data.max_number_attempts,
                    drop_delay: data.drop_delay,
                    delivery_decal: data.delivery_decal.clone(),
                    delivery_decal_radius: data.delivery_decal_radius,
                    ..DeliverPayloadData::default()
                };
                let first = first_transport.expect("a delivery has a transport");
                deliver_payload(
                    list,
                    ctx,
                    first,
                    delivering,
                    destination,
                    destination,
                    &payload,
                )?;
            } else if let Some(module) = module {
                choose_locomotor_set(list, ctx, member, module, LOCOMOTORSET_NORMAL);
                ai_move_to_and_evacuate(
                    list,
                    ctx,
                    member,
                    module,
                    destination,
                    info.transports_exit,
                    CommandSource::Script,
                )?;
            }
        } else if list.objects[member].disabled_mask & DISABLED_HELD == 0 {
            if let Some(module) = module {
                choose_locomotor_set(list, ctx, member, module, LOCOMOTORSET_NORMAL);
                ai_move_to_position(
                    list,
                    ctx,
                    member,
                    module,
                    destination,
                    CommandSource::Script,
                )?;
            }
        }
    }
    Ok(())
}
