// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! GLA tunnel networks: `TunnelTracker` and its save format, `TunnelContain`
//! adding, updating and putting out riders, and the network's nemesis
//! (TunnelTracker.cpp, TunnelContain.cpp).

use super::*;

/// The tracker a tunnel or cave shares: a tunnel's controlling player's, or
/// that of a cave's index.
pub(super) fn tunnel_system<'a>(
    list: &'a ObjectList,
    ctx: &'a NewObjectContext<'_>,
    tunnel: usize,
) -> Option<&'a TunnelTracker> {
    if let Some(cave) = cave_state(list, tunnel) {
        return cave_tracker(list, cave.cave_index);
    }
    let player = controlling_player(list, ctx, tunnel);
    ctx.players.players[player].tunnel_system.as_ref()
}

pub(super) fn tunnel_system_mut<'a>(
    list: &'a mut ObjectList,
    ctx: &'a mut NewObjectContext<'_>,
    tunnel: usize,
) -> Option<&'a mut TunnelTracker> {
    if let Some(index) = cave_state(list, tunnel).map(|cave| cave.cave_index) {
        return cave_tracker_mut(list, index);
    }
    let player = controlling_player(list, ctx, tunnel);
    ctx.players.players[player].tunnel_system.as_mut()
}

/// What `TunnelTracker::xfer` leaves for `TunnelTracker::loadPostProcess`:
/// the contain IDs as the file lists them, and `m_tunnelCount`, which the
/// port derives from `tunnel_ids.len()` instead of caching.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TunnelTrackerPending {
    pub contain_ids: Vec<crate::object::ObjectId>,
    pub tunnel_count: u32,
}

impl TunnelTracker {
    /// `TunnelTracker::xfer` (`reference/ea-TunnelTracker.cpp:310-355`).
    ///
    /// The retail 1.04 layout is version 1, the tunnel ID list, the contain
    /// count and IDs, then the tunnel count. `m_curNemesisID` and
    /// `m_nemesisTimestamp` are not in the file, so the destination's values
    /// stay as they were on load. The contain IDs cannot be resolved until
    /// `CHUNK_GameLogic` has made the objects, so loading returns them in
    /// [`TunnelTrackerPending`] for [`tunnel_tracker_load_post_process`].
    pub fn xfer(
        &mut self,
        list: &ObjectList,
        xfer: &mut dyn Xfer,
    ) -> io::Result<TunnelTrackerPending> {
        xfer_tunnel_tracker(self, list, xfer)
    }
}

/// `TunnelTracker::xfer`'s save and load halves.
///
/// The community version 2 that drops the trailing tunnel count is not the
/// target; `RETAIL_COMPATIBLE_XFER_SAVE` keeps version 1 and the count
/// (`reference/community-TunnelTracker.cpp:440-510`).
pub fn xfer_tunnel_tracker(
    tracker: &mut TunnelTracker,
    list: &ObjectList,
    xfer: &mut dyn Xfer,
) -> io::Result<TunnelTrackerPending> {
    let saving = xfer.mode() == XferMode::Save;

    // Resolve the port's object indexes to IDs before writing anything, so
    // an index that no longer names a live object fails without a partial
    // record. Retail's `m_containList` already holds objects.
    let file_contain_ids = if saving {
        tracker
            .contained
            .iter()
            .map(|&object| {
                list.objects.get(object).map(|o| o.id).ok_or_else(|| {
                    invalid_data(format!(
                        "a tunnel tracker contains a missing object index {object}"
                    ))
                })
            })
            .collect::<io::Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let file_tunnel_count = if saving {
        u32::try_from(tracker.tunnel_ids.len())
            .map_err(|_| invalid_data("a tunnel tracker has more tunnel IDs than fit in a u32"))?
    } else {
        0
    };

    let mut version: XferVersion = 1;
    xfer.xfer_version(&mut version, 1)?;

    // `XferLoad::xferSTLObjectIDList` starts with an empty list. The port's
    // helper rejects a nonempty destination, so clear it as the load does.
    if !saving {
        tracker.tunnel_ids.clear();
    }
    xfer.xfer_stl_object_id_list(&mut tracker.tunnel_ids)?;

    let mut contain_count = i32::try_from(file_contain_ids.len())
        .map_err(|_| invalid_data("a tunnel tracker contains more objects than fit in an Int"))?;
    xfer.xfer_int(&mut contain_count)?;

    if saving {
        for mut id in file_contain_ids {
            xfer.xfer_object_id(&mut id)?;
        }
        let mut tunnel_count = file_tunnel_count;
        xfer.xfer_unsigned_int(&mut tunnel_count)?;
        return Ok(TunnelTrackerPending {
            contain_ids: Vec::new(),
            tunnel_count,
        });
    }

    if contain_count < 0 {
        return Err(invalid_data(format!(
            "a tunnel tracker's contain count {contain_count} is negative"
        )));
    }
    let mut contain_ids = Vec::new();
    for _ in 0..contain_count {
        let mut id = crate::object::INVALID_ID;
        xfer.xfer_object_id(&mut id)?;
        contain_ids.push(id);
    }
    let mut tunnel_count = 0;
    xfer.xfer_unsigned_int(&mut tunnel_count)?;
    Ok(TunnelTrackerPending {
        contain_ids,
        tunnel_count,
    })
}

/// `TunnelTracker::loadPostProcess` (`reference/ea-TunnelTracker.cpp:360-390`):
/// resolve the file's contain IDs through `ObjectList` and rebuild
/// `contained` as object indexes in file order. A missing object throws
/// `SC_INVALID_DATA`, which is an [`io::ErrorKind::InvalidData`] here. The
/// resolved indexes go into a local vector first, so a failure leaves the
/// tracker's list as it was.
pub fn tunnel_tracker_load_post_process(
    tracker: &mut TunnelTracker,
    pending: TunnelTrackerPending,
    list: &ObjectList,
) -> io::Result<()> {
    if !tracker.contained.is_empty() {
        return Err(invalid_data(
            "a tunnel tracker's contain list should be empty before load post processing",
        ));
    }
    let mut contained = Vec::new();
    for id in pending.contain_ids {
        let Some(object) = list.find(id) else {
            return Err(invalid_data(format!(
                "a tunnel tracker's saved contain ID {id} names no object"
            )));
        };
        contained.push(object);
    }
    tracker.contained = contained;
    Ok(())
}

pub(super) fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// A `TunnelContain` or `CaveContain`, whose riders are on a shared tracker.
pub(crate) fn has_tunnel_contain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    (0..list.objects[object].modules.len()).any(|module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::TunnelContain(_) | ModuleData::CaveContain(_))
        )
    })
}

/// `OpenContain::addToContain` of a `TunnelContain` or `CaveContain`, then its
/// `onContaining`: on the shared list, out of the world and held. The first
/// into a set of caves takes them all for its player
/// (`recalcApparentControllingPlayer`).
pub(super) fn add_to_tunnel(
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
    if let Some(tunnels) = tunnel_system_mut(list, ctx, container) {
        tunnels.contained.push(rider);
    }
    remove_obj_from_world(list, ctx, rider)?;
    // `TunnelContain::onContaining` begins with `OpenContain::onContaining`:
    // the container's `SoundEnter` (a tunnel's load sounds stay enabled).
    open_contain_on_containing(list, ctx, container, true);
    set_disabled(list, rider, DISABLED_HELD, ctx);
    // `TunnelContain::onContaining`'s `recordUnitEnteredTunnelNetwork()`;
    // `CaveContain`'s records nothing.
    if matches!(
        contain_module_data(list, ctx, container),
        Some(ModuleData::TunnelContain(_))
    ) {
        let player = controlling_player(list, ctx, rider);
        if let Some(stats) = crate::academy::stats(ctx, player) {
            stats.units_entered_tunnel_network += 1;
        }
    }
    let team = list.objects[container].team;
    if let Some(cave) = cave_state_mut(list, container) {
        if cave.original_team.is_none() {
            cave.original_team = Some(team);
        }
        if contain_count(list, ctx, container) == 1 {
            let player = controlling_player(list, ctx, rider);
            let team = ctx.players.players[player].default_team;
            change_team_on_all_connected_caves(list, ctx, container, team, true)?;
        }
    }
    // `TunnelContain::onContaining`: `OpenContain::addToContain` calls it
    // after taking the rider out of the world and before `onContainedBy`
    // records the container, so this look is made while the rider is still
    // outdoors. `onContainedBy` then queues that look's undo along with the
    // old one (`reference/ea-TunnelContain.cpp:201-213`,
    // `reference/ea-OpenContain.cpp:340-365`).
    handle_partition_cell_maintenance(list, ctx, rider);
    on_contained_by(list, ctx, container, rider, true);
    // `doLoadSound`, after `onContainedBy`.
    if let Some(module) = tunnel_contain_module(list, ctx, container) {
        open_contain_load_sound(list, ctx, container, module, true, true);
    }
    Ok(())
}

/// The container's `TunnelContain` or `CaveContain` module.
pub(super) fn tunnel_contain_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Option<usize> {
    (0..list.objects[container].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, container, module),
            Some(ModuleData::TunnelContain(_) | ModuleData::CaveContain(_))
        )
    })
}

/// `TunnelTracker::onTunnelDestroyed`, if the tunnel is registered, as it
/// dies or is deleted: with no tunnels left, everyone inside dies in the
/// cave-in; otherwise those who came in by this one have come in by the
/// first left.
pub(crate) fn on_tunnel_destroyed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
) -> io::Result<()> {
    let id = list.objects[tunnel].id;
    let Some(tunnels) = tunnel_system_mut(list, ctx, tunnel) else {
        return Ok(());
    };
    if !tunnels.tunnel_ids.contains(&id) {
        return Ok(());
    }
    tunnels.tunnel_ids.retain(|&other| other != id);
    let first = tunnels.tunnel_ids.first().copied();
    let riders = if first.is_none() {
        std::mem::take(&mut tunnels.contained)
    } else {
        tunnels.contained.clone()
    };
    let Some(first) = first else {
        for rider in riders {
            on_removed_from(list, ctx, rider);
            crate::destroy::destroy_object(list, ctx, rider)?;
        }
        return Ok(());
    };
    if let Some(valid) = list.find(first) {
        for rider in riders {
            if list.objects[rider].contained_by == Some(tunnel) {
                on_contained_by(list, ctx, valid, rider, true);
            }
        }
    }
    Ok(())
}

/// `TunnelTracker::updateNemesis`, with what `getCurNemesis` found.
pub(super) fn update_nemesis_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    tunnels: &mut TunnelTracker,
    current: Option<usize>,
    target: usize,
) {
    let thing = &ctx.things.templates[list.objects[target].template];
    let can_be = ["VEHICLE", "STRUCTURE", "INFANTRY", "AIRCRAFT"]
        .iter()
        .any(|kind| is_kind_of(thing, kind));
    match current {
        None if can_be => {
            tunnels.cur_nemesis = list.objects[target].id;
            tunnels.nemesis_timestamp = ctx.frame;
        }
        Some(nemesis) if nemesis == target => tunnels.nemesis_timestamp = ctx.frame,
        _ => {}
    }
}

/// `TunnelTracker::updateNemesis`, of a tunnel's system.
pub(super) fn update_tunnel_nemesis(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
    target: usize,
) {
    let current = current_tunnel_nemesis(list, ctx, tunnel);
    let Some(mut tunnels) = tunnel_system(list, ctx, tunnel).cloned() else {
        return;
    };
    update_nemesis_of(list, ctx, &mut tunnels, current, target);
    if let Some(system) = tunnel_system_mut(list, ctx, tunnel) {
        *system = tunnels;
    }
}

/// `TunnelTracker::updateNemesis`, of a player's system.
pub(crate) fn update_player_tunnel_nemesis(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    target: usize,
) {
    let current = player_tunnel_nemesis(list, ctx, player);
    let Some(mut tunnels) = ctx.players.players[player].tunnel_system.take() else {
        return;
    };
    update_nemesis_of(list, ctx, &mut tunnels, current, target);
    ctx.players.players[player].tunnel_system = Some(tunnels);
}

/// The nemesis, if one remembered for four seconds can be seen and is alive.
pub(super) fn living_nemesis(
    list: &ObjectList,
    now: u32,
    nemesis: u32,
    stamp: u32,
) -> Option<usize> {
    if nemesis == crate::object::INVALID_ID || stamp + 4 * 30 < now {
        return None;
    }
    list.find(nemesis).filter(|&target| {
        let o = &list.objects[target];
        let hidden = o.status & status_bit!("STEALTHED") != 0
            && o.status & (status_bit!("DETECTED") | status_bit!("DISGUISED")) == 0;
        !hidden && !o.effectively_dead
    })
}

/// `TunnelTracker::getCurNemesis`, of a tunnel's system.
pub(crate) fn current_tunnel_nemesis(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
) -> Option<usize> {
    let tunnels = tunnel_system(list, ctx, tunnel)?;
    let target = living_nemesis(
        list,
        ctx.frame,
        tunnels.cur_nemesis,
        tunnels.nemesis_timestamp,
    );
    if target.is_none() {
        if let Some(tunnels) = tunnel_system_mut(list, ctx, tunnel) {
            tunnels.cur_nemesis = crate::object::INVALID_ID;
        }
    }
    target
}

/// `TunnelTracker::getCurNemesis`, of a player's system.
pub(crate) fn player_tunnel_nemesis(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> Option<usize> {
    let now = ctx.frame;
    let tunnels = ctx.players.players[player].tunnel_system.as_mut()?;
    let target = living_nemesis(list, now, tunnels.cur_nemesis, tunnels.nemesis_timestamp);
    if target.is_none() {
        tunnels.cur_nemesis = crate::object::INVALID_ID;
    }
    target
}

/// `TunnelContain::update`, with `OpenContain`'s: the door, then healing all in
/// the system (`healObjects`), and an enemy that hit this one lately is the
/// system's nemesis.
pub(crate) fn update_tunnel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
    module: usize,
    d: &TunnelContainModuleData,
) -> io::Result<()> {
    update_door(list, tunnel, module);
    let Some(tunnels) = tunnel_system(list, ctx, tunnel) else {
        return Ok(());
    };
    let frames = d.frames_for_full_heal;
    for rider in tunnels.contained.clone() {
        let o = &list.objects[rider];
        let max = crate::body::max_health(o);
        let amount = if ctx.frame.wrapping_sub(o.contained_by_frame) as f32 >= frames {
            max
        } else {
            max / frames
        };
        crate::body::attempt_healing(list, ctx, rider, amount, None)?;
    }
    let o = &list.objects[tunnel];
    let Some(ModuleState::ActiveBody(body)) = o.body.map(|m| &o.modules[m].state) else {
        return Ok(());
    };
    if body.last_damage_timestamp != 0xffff_ffff
        && body.last_damage_timestamp.wrapping_add(30) > ctx.frame
    {
        if let Some(attacker) = list.find(crate::body::last_damage_source(o)) {
            if relationship(list, ctx, tunnel, attacker) == Relationship::Enemies {
                update_tunnel_nemesis(list, ctx, tunnel, attacker);
            }
        }
    }
    Ok(())
}

/// `OpenContain::exitObjectViaDoor` for a tunnel, putting out an object
/// it does not hold (a spawn; the tunnel system's riders are not
/// ported). `TunnelContain::removeFromContain` first tells both of the
/// removal even so ([`tunnel_on_removing`]); then the door opens for the
/// door open time, if it has one. With exit paths, the object goes to
/// the art's `ExitStart` bone (several paths, cycled through, are not
/// ported) ([`leave_by_exit_path`]). Without exit paths, the object is only
/// added to the pathfinder's map.
pub(crate) fn exit_tunnel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    exit: usize,
) -> io::Result<()> {
    let open = match module_data(list, ctx, container, module) {
        Some(ModuleData::TunnelContain(d)) => &d.open,
        Some(ModuleData::CaveContain(d)) => &d.open,
        _ => unreachable!("a TunnelContain or CaveContain module"),
    };
    let (door_open_time, exits) = (open.door_open_time, open.number_of_exit_paths);
    tunnel_on_removing(list, ctx, container, exit)?;
    *door_close_countdown(list, container, module) = door_open_time;
    if door_open_time != 0 {
        let c = &mut list.objects[container].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_CLOSING")) | condition_bit("DOOR_1_OPENING");
    }
    if exits <= 0 {
        add_object_to_pathfind_map(list, ctx, exit);
        return Ok(());
    }
    if exits > 1 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a container's several exit paths are not ported",
        ));
    }
    leave_by_exit_path(list, ctx, container, exit, b"ExitStart", b"ExitEnd")
}

/// `OpenContain::exitObjectInAHurry` of a tunnel or cave, which
/// `TunnelContain` inherits: as [`exit_tunnel`], but the rider leaves by
/// `doQuickExit` ([`leave_in_a_hurry`]).
pub(crate) fn exit_object_in_a_hurry(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    exit: usize,
) -> io::Result<()> {
    let module = (0..list.objects[container].modules.len())
        .find(|&module| {
            matches!(
                module_data(list, ctx, container, module),
                Some(ModuleData::TunnelContain(_) | ModuleData::CaveContain(_))
            )
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "a hurried exit from a container other than a tunnel is not ported",
            )
        })?;
    let open = match module_data(list, ctx, container, module) {
        Some(ModuleData::TunnelContain(d)) => &d.open,
        Some(ModuleData::CaveContain(d)) => &d.open,
        _ => unreachable!("a TunnelContain or CaveContain module"),
    };
    let (door_open_time, exits) = (open.door_open_time, open.number_of_exit_paths);
    tunnel_on_removing(list, ctx, container, exit)?;
    *door_close_countdown(list, container, module) = door_open_time;
    if door_open_time != 0 {
        let c = &mut list.objects[container].module_conditions;
        *c = (*c & !condition_bit("DOOR_1_CLOSING")) | condition_bit("DOOR_1_OPENING");
    }
    if exits <= 0 {
        add_object_to_pathfind_map(list, ctx, exit);
        return Ok(());
    }
    if exits > 1 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a container's several exit paths are not ported",
        ));
    }
    leave_in_a_hurry(list, ctx, container, exit, b"ExitStart", b"ExitEnd")
}

/// `TunnelContain::removeFromContain`'s events, which it sends before it
/// checks that the tunnel system holds the object:
/// `TunnelContain::onRemoving` (after `OpenContain`'s exit sounds) lets
/// the object go from being held, registers
/// it with the partition if it is not, puts it at the tunnel's position
/// and sets its safe occlusion frame (the drawable is taken to exist);
/// then `Object::onRemovedFrom` clears its masked and unselectable
/// status and its container, and redoes its looks where it is. The
/// controlling player must have a tunnel system (the original dereferences
/// it), and an object the system does not hold is left as it is.
pub(super) fn tunnel_on_removing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    object: usize,
) -> io::Result<()> {
    // `OpenContain::onRemoving`: the container's `SoundExit` and the
    // rider's `SoundFallingFromPlane`.
    open_contain_on_removing(list, ctx, container, object);
    // Object::clearDisabled acts on a type disabled at all (NEVER is 0).
    if list.objects[object].disabled_till_frame[DISABLED_HELD] != 0 {
        clear_disabled(list, object, DISABLED_HELD, ctx);
    }
    register_object(list, object);
    let pos = list.objects[container].position;
    set_position(list, ctx, object, pos)?;
    let delay = ctx.things.templates[list.objects[object].template].occlusion_delay;
    list.objects[object].safe_occlusion_frame = ctx.frame.wrapping_add(delay);
    // `doUnloadSound`, which ends `TunnelContain::onRemoving`.
    if let Some(module) = tunnel_contain_module(list, ctx, container) {
        open_contain_load_sound(list, ctx, container, module, false, true);
    }
    let o = &mut list.objects[object];
    o.status &= !(OBJECT_STATUS_MASKED | OBJECT_STATUS_UNSELECTABLE);
    o.contained_by = None;
    o.contained_by_frame = 0;
    handle_partition_cell_maintenance(list, ctx, object);
    let Some(tunnels) = tunnel_system_mut(list, ctx, container) else {
        // A null owning player is game teardown in the original, which
        // returns after the removal events above.
        return Ok(());
    };
    if !tunnels.contained.contains(&object) {
        return Ok(());
    }
    tunnels.contained.retain(|&rider| rider != object);
    // CaveContain::onRemoving, with no one left: back to the original team.
    let empty = tunnels.contained.is_empty();
    if empty {
        if let Some(cave) = cave_state(list, container) {
            let original = cave.original_team;
            change_team_on_all_connected_caves(list, ctx, container, original, false)?;
        }
    }
    Ok(())
}
