// Based on EA's OpenContain.cpp, TransportContain.cpp, OverlordContain.cpp,
// HelixContain.cpp, RiderChangeContain.cpp, InternetHackContain.cpp,
// RailedTransportContain.cpp, GarrisonContain.cpp, TunnelContain.cpp,
// CaveContain.cpp, HealContain.cpp, MobNexusContain.cpp and
// ParachuteContain.cpp (each class's xfer); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The contain module classes' `xfer`s (`Source/GameLogic/Object/Contain/`).
//!
//! Every class extends `OpenContain::xfer` ([`open_contain`]). The riders
//! are saved by `ObjectID` as retail saves them and found again with
//! `ObjectList::find` on a load, which is in place. The containers whose
//! list the port does not keep (a plain `OpenContain`, a `MobNexusContain`,
//! a `HealContain`) save the objects naming them as their container, in
//! the order they entered; their load leaves that to `Object::xfer`'s
//! `m_containedBy`.
use super::{update_module, ModuleXfer, ModuleXferArgs};
use crate::contain::{GarrisonPoint, GarrisonPoints, GarrisonState, TransportContain};
use crate::module::ModuleState;
use crate::object::{ObjectId, ObjectList, INVALID_ID};
use crate::object_xfer::{invalid, version, xfer_bit_names};
use iron_dunes_core::xfer::{Coord3D, Xfer, XferMode};
use iron_dunes_data::module::MODEL_CONDITION_NAMES;
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"OpenContain" => ModuleXfer::retail(plain_open_contain),
        b"TransportContain" => ModuleXfer::with_extras(transport_class, transport_extras),
        b"RailedTransportContain" | b"InternetHackContain" => {
            ModuleXfer::with_extras(derived_transport, transport_extras)
        }
        b"OverlordContain" => ModuleXfer::with_extras(overlord, transport_extras),
        b"HelixContain" => ModuleXfer::with_extras(helix, transport_extras),
        b"RiderChangeContain" => ModuleXfer::with_extras(rider_change, transport_extras),
        b"GarrisonContain" => ModuleXfer::with_extras(garrison, garrison_extras),
        b"TunnelContain" => ModuleXfer::retail(tunnel),
        b"CaveContain" => ModuleXfer::retail(cave),
        b"HealContain" => ModuleXfer::retail(heal),
        b"MobNexusContain" => ModuleXfer::retail(mob_nexus),
        b"ParachuteContain" => ModuleXfer::retail(parachute),
        _ => return None,
    })
}

/// `OpenContain::MAX_FIRE_POINTS`.
const MAX_FIRE_POINTS: usize = 32;

/// `MAX_GARRISON_POINTS` and `MAX_GARRISON_POINT_CONDITIONS`.
const MAX_GARRISON_POINTS: usize = 40;
const MAX_GARRISON_POINT_CONDITIONS: usize = 3;

/// `OBJECT_STATUS_DETECTED`.
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;

/// What `OpenContain::xfer` carries of the class's own state: written as
/// the class gives it, and handed back read on a load.
struct OpenContainPart {
    /// `m_containList`, by ID.
    contained: Vec<ObjectId>,
    player_entered_mask: u16,
    stealth_units_contained: u32,
    door_close_countdown: u32,
    condition_state: u128,
    which_exit_path: i32,
    passenger_allowed_to_fire: bool,
}

/// `OpenContain::xfer` version 2 (`Contain/OpenContain.cpp:1598-1767`).
///
/// The rally point is the module's [`crate::module::Module::rally_point`].
/// What the port does not model is written as retail's constructor leaves
/// it and ignored on a load: the load and unload sound frames (audio), the
/// fire point cache (the port finds the `FIREPOINT` bones again on each
/// redeploy: 32 identity matrices, a start of -1, and nothing looked up)
/// and the enter and exit wishes (`m_objectEnterExitInfo`, none).
fn open_contain(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
    part: &mut OpenContainPart,
) -> io::Result<()> {
    let version = version(xfer, 2)?;
    update_module(xfer, args)?;
    let loading = xfer.mode() == XferMode::Load;
    let mut count = part.contained.len() as u32;
    xfer.xfer_unsigned_int(&mut count)?;
    if loading {
        part.contained.clear();
        for _ in 0..count {
            let mut id = INVALID_ID;
            xfer.xfer_object_id(&mut id)?;
            part.contained.push(id);
        }
    } else {
        for id in &mut part.contained {
            xfer.xfer_object_id(id)?;
        }
    }
    xfer.xfer_unsigned_short(&mut part.player_entered_mask)?;
    // `m_lastUnloadSoundFrame` and `m_lastLoadSoundFrame`: audio.
    for mut sound_frame in [0u32; 2] {
        xfer.xfer_unsigned_int(&mut sound_frame)?;
    }
    xfer.xfer_unsigned_int(&mut part.stealth_units_contained)?;
    xfer.xfer_unsigned_int(&mut part.door_close_countdown)?;
    xfer_bit_names(xfer, &mut part.condition_state, &MODEL_CONDITION_NAMES)?;
    // `m_firePoints`: identity matrices, as rows of four.
    for _ in 0..MAX_FIRE_POINTS {
        for row in 0..3 {
            for column in 0..4 {
                let mut value = if row == column { 1.0f32 } else { 0.0 };
                xfer.xfer_real(&mut value)?;
            }
        }
    }
    // `m_firePointStart`, `m_firePointNext`, `m_firePointSize` and
    // `m_noFirePointsInArt`.
    for mut value in [-1i32, 0, 0] {
        xfer.xfer_int(&mut value)?;
    }
    let mut no_fire_points_in_art = false;
    xfer.xfer_bool(&mut no_fire_points_in_art)?;
    let module = args.module();
    let [x, y, z] = module.rally_point.unwrap_or([0.0; 3]);
    let mut rally_point = Coord3D { x, y, z };
    let mut rally_point_exists = module.rally_point.is_some();
    xfer.xfer_coord3d(&mut rally_point)?;
    xfer.xfer_bool(&mut rally_point_exists)?;
    if loading {
        module.rally_point =
            rally_point_exists.then_some([rally_point.x, rally_point.y, rally_point.z]);
    }
    // `m_objectEnterExitInfo`: none kept; a load reads past them.
    let mut enter_exit_count = 0u16;
    xfer.xfer_unsigned_short(&mut enter_exit_count)?;
    for _ in 0..enter_exit_count {
        let mut id = INVALID_ID;
        xfer.xfer_object_id(&mut id)?;
        let mut enter_exit_type = 0u32;
        xfer.xfer_unsigned_int(&mut enter_exit_type)?;
    }
    xfer.xfer_int(&mut part.which_exit_path)?;
    if version >= 2 {
        xfer.xfer_bool(&mut part.passenger_allowed_to_fire)?;
    }
    Ok(())
}

/// The IDs of objects by index.
fn ids(list: &ObjectList, objects: &[usize]) -> Vec<ObjectId> {
    objects.iter().map(|&o| list.objects[o].id).collect()
}

/// The objects of IDs, as `OpenContain::loadPostProcess` finds them.
fn find_all(list: &ObjectList, ids: &[ObjectId]) -> io::Result<Vec<usize>> {
    ids.iter()
        .map(|&id| {
            list.find(id).ok_or_else(|| {
                invalid(format!(
                    "OpenContain::loadPostProcess - Unable to find object {id}"
                ))
            })
        })
        .collect()
}

/// The container's module data's `OpenContainModuleData` part.
fn open_data<'a>(
    args: &ModuleXferArgs<'_, 'a>,
) -> io::Result<&'a iron_dunes_data::module::OpenContainModuleData> {
    crate::upgrade::module_data(args.list, args.ctx, args.object, args.module)
        .and_then(crate::contain::open_contain_data)
        .ok_or_else(|| invalid("a contain module without its data"))
}

/// The `STEALTH_GARRISON` riders among `riders`, as `addToContainList`
/// counts them.
fn stealth_count(args: &ModuleXferArgs<'_, '_>, riders: &[usize]) -> u32 {
    riders
        .iter()
        .filter(|&&r| {
            let template = &args.ctx.things.templates[args.list.objects[r].template];
            crate::game_logic::is_kind_of(template, "STEALTH_GARRISON")
        })
        .count() as u32
}

/// `m_whichExitPath` of a container whose state the port does not keep:
/// the spawner's copy on the same object, or the constructor's 1.
fn spawner_exit_path(args: &ModuleXferArgs<'_, '_>) -> i32 {
    args.list.objects[args.object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn.contain_which_exit_path),
            _ => None,
        })
        .unwrap_or(1)
}

/// The `OpenContain` part of a container whose state the port does not
/// keep beyond, perhaps, its door: the riders naming it as their
/// container, no player entered since its last update, the drawable's
/// conditions as its update last saw them, and the template's
/// `PassengersAllowedToFire`.
fn derived_part(
    args: &ModuleXferArgs<'_, '_>,
    riders: &[usize],
    door_close_countdown: u32,
) -> io::Result<OpenContainPart> {
    Ok(OpenContainPart {
        contained: ids(args.list, riders),
        player_entered_mask: 0,
        stealth_units_contained: stealth_count(args, riders),
        door_close_countdown,
        condition_state: args.list.objects[args.object].module_conditions,
        which_exit_path: spawner_exit_path(args),
        passenger_allowed_to_fire: open_data(args)?.passengers_allowed_to_fire,
    })
}

/// `OpenContain::xfer` of a plain `OpenContain`, which keeps no state of
/// its own in the port: its door never opens.
fn plain_open_contain(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let riders = crate::contain::contained_by_riders(args.list, args.object);
    let mut part = derived_part(args, &riders, 0)?;
    open_contain(xfer, args, &mut part)
}

/// `MobNexusContain::xfer` version 1 (`Contain/MobNexusContain.cpp:472-486`):
/// the open contain, then `m_extraSlotsInUse`, each rider's transport
/// slots beyond its first.
fn mob_nexus(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let riders = crate::contain::contained_by_riders(args.list, args.object);
    let mut part = derived_part(args, &riders, 0)?;
    let mut extra_slots: i32 = riders
        .iter()
        .map(|&r| crate::contain::get_transport_slot_count(args.list, args.ctx, r) - 1)
        .sum();
    open_contain(xfer, args, &mut part)?;
    xfer.xfer_int(&mut extra_slots)
}

/// The door countdown of a `HealContain` or `TunnelContain`, the only
/// state the port keeps of them.
fn open_contain_door<'a>(args: &'a mut ModuleXferArgs<'_, '_>) -> io::Result<&'a mut u32> {
    match args.state() {
        ModuleState::OpenContain {
            door_close_countdown,
            ..
        } => Ok(door_close_countdown),
        _ => Err(invalid("a heal or tunnel contain module without its state")),
    }
}

/// The `m_conditionState` a `HealContain`'s update keeps.
fn open_contain_condition<'a>(args: &'a mut ModuleXferArgs<'_, '_>) -> io::Result<&'a mut u128> {
    match args.state() {
        ModuleState::OpenContain {
            condition_state, ..
        } => Ok(condition_state),
        _ => Err(invalid("a heal contain module without its state")),
    }
}

/// `HealContain::xfer` version 1 (`Contain/HealContain.cpp:200-211`): the
/// open contain, whose riders are the objects naming the pad as theirs,
/// and the condition its update last saw.
fn heal(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let door = *open_contain_door(args)?;
    let condition = *open_contain_condition(args)?;
    let riders = crate::contain::contained_by_riders(args.list, args.object);
    let mut part = derived_part(args, &riders, door)?;
    part.condition_state = condition;
    open_contain(xfer, args, &mut part)?;
    *open_contain_door(args)? = part.door_close_countdown;
    *open_contain_condition(args)? = part.condition_state;
    Ok(())
}

/// `TunnelContain::xfer` version 1 (`Contain/TunnelContain.cpp:524-541`):
/// the open contain, whose own list stays empty (the riders are the
/// tunnel tracker's), then `m_needToRunOnBuildComplete`, which
/// `onObjectCreated` clears as the tunnel is made, and
/// `m_isCurrentlyRegistered`: whether the controlling player's tunnel
/// system lists the tunnel.
fn tunnel(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let door = *open_contain_door(args)?;
    let mut part = derived_part(args, &[], door)?;
    let player = crate::upgrade::controlling_player(args.list, args.ctx, args.object);
    let id = args.list.objects[args.object].id;
    let mut registered = args.ctx.players.players[player]
        .tunnel_system
        .as_ref()
        .is_some_and(|t| t.tunnel_ids.contains(&id));
    open_contain(xfer, args, &mut part)?;
    *open_contain_door(args)? = part.door_close_countdown;
    let mut need_to_run_on_build_complete = false;
    xfer.xfer_bool(&mut need_to_run_on_build_complete)?;
    xfer.xfer_bool(&mut registered)
}

/// A `TeamID` (`xferUser` of four bytes) for an optional team, 0
/// (`TEAM_ID_INVALID`) for none; a load finds the team by it.
fn xfer_team(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
    team: Option<usize>,
    what: &str,
) -> io::Result<Option<usize>> {
    let mut id = team.map_or(0, |t| args.ctx.teams.teams[t].id);
    xfer.xfer_unsigned_int(&mut id)?;
    if id == 0 {
        return Ok(None);
    }
    args.ctx
        .teams
        .find_team_by_id(id)
        .map(Some)
        .ok_or_else(|| invalid(format!("{what}::xfer - Unable to find original team by id")))
}

/// `CaveContain::xfer` version 1 (`Contain/CaveContain.cpp:384-425`): the
/// open contain, whose own list stays empty (the riders are the cave
/// tracker's), then `m_needToRunOnBuildComplete`, `m_caveIndex` and the
/// original team.
fn cave(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let ModuleState::Cave(state) = args.state() else {
        return Err(invalid("a cave contain module without its state"));
    };
    let door = state.door_close_countdown;
    let mut part = derived_part(args, &[], door)?;
    open_contain(xfer, args, &mut part)?;
    let ModuleState::Cave(state) = args.state() else {
        unreachable!("a cave's state");
    };
    state.door_close_countdown = part.door_close_countdown;
    xfer.xfer_bool(&mut state.need_to_run_on_build_complete)?;
    xfer.xfer_int(&mut state.cave_index)?;
    let original_team = state.original_team;
    let team = xfer_team(xfer, args, original_team, "CaveContain")?;
    let ModuleState::Cave(state) = args.state() else {
        unreachable!("a cave's state");
    };
    state.original_team = team;
    Ok(())
}

/// A transport's or an overlord's state.
fn transport_state<'a>(
    args: &'a mut ModuleXferArgs<'_, '_>,
) -> io::Result<&'a mut TransportContain> {
    match args.state() {
        ModuleState::Transport(c) | ModuleState::Overlord(c) => Ok(c),
        _ => Err(invalid("a transport contain module without its state")),
    }
}

/// The `OpenContain` part of a [`TransportContain`], kept whole.
fn transport_part(
    args: &ModuleXferArgs<'_, '_>,
    c: &TransportContain,
    data_allows_fire: bool,
) -> OpenContainPart {
    OpenContainPart {
        contained: ids(args.list, &c.contained),
        player_entered_mask: c.player_entered_mask as u16,
        stealth_units_contained: c.stealth_units_contained as u32,
        door_close_countdown: c.door_close_countdown,
        condition_state: c.condition_state,
        which_exit_path: c.which_exit_path,
        passenger_allowed_to_fire: data_allows_fire || c.passengers_allowed_to_fire_set,
    }
}

/// A loaded `OpenContain` part back into a [`TransportContain`]. Whether
/// passengers may fire is the template's unless an upgrade set it, which
/// the extras keep.
fn apply_transport_part(c: &mut TransportContain, part: &OpenContainPart, riders: Vec<usize>) {
    c.contained = riders;
    c.player_entered_mask = u32::from(part.player_entered_mask);
    c.stealth_units_contained = part.stealth_units_contained as i32;
    c.door_close_countdown = part.door_close_countdown;
    c.condition_state = part.condition_state;
    c.which_exit_path = part.which_exit_path;
}

/// `TransportContain::xfer` version 1
/// (`Contain/TransportContain.cpp:678-698`): the open contain, then
/// `m_payloadCreated`, `m_extraSlotsInUse` and `m_frameExitNotBusy`.
///
/// A `RiderChangeContain`'s copy of the frame holds its
/// `m_scuttledOnFrame` in the port, as its `isExitBusy` never asks; the
/// base class's frame, which only `isExitBusy` reads, is written as 0.
fn transport_contain(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
    rider_change: bool,
) -> io::Result<()> {
    version(xfer, 1)?;
    let allows_fire = open_data(args)?.passengers_allowed_to_fire;
    let c = transport_state(args)?.clone();
    let mut part = transport_part(args, &c, allows_fire);
    open_contain(xfer, args, &mut part)?;
    let loading = xfer.mode() == XferMode::Load;
    let riders = if loading {
        find_all(args.list, &part.contained)?
    } else {
        c.contained
    };
    let c = transport_state(args)?;
    if loading {
        apply_transport_part(c, &part, riders);
    }
    xfer.xfer_bool(&mut c.payload_created)?;
    xfer.xfer_int(&mut c.extra_slots_in_use)?;
    if rider_change {
        let mut frame_exit_not_busy = 0;
        xfer.xfer_unsigned_int(&mut frame_exit_not_busy)
    } else {
        xfer.xfer_unsigned_int(&mut c.frame_exit_not_busy)
    }
}

/// `TransportContain` as a class of its own.
fn transport_class(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    transport_contain(xfer, args, false)
}

/// `RailedTransportContain::xfer`
/// (`Contain/RailedTransportContain.cpp:136-147`) and
/// `InternetHackContain::xfer` (`Contain/InternetHackContain.cpp:109-120`),
/// version 1: the transport contain alone.
fn derived_transport(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    transport_contain(xfer, args, false)
}

/// `OverlordContain::xfer` version 1 (`Contain/OverlordContain.cpp:613-626`):
/// the transport contain, then `m_redirectionActivated`.
fn overlord(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    transport_contain(xfer, args, false)?;
    xfer.xfer_bool(&mut transport_state(args)?.redirection_activated)
}

/// `HelixContain::xfer` version 2 (`Contain/HelixContain.cpp:455-470`):
/// `m_portableStructureID` first, then the transport contain.
fn helix(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let version = version(xfer, 2)?;
    if version >= 2 {
        let c = transport_state(args)?;
        let mut id = c.portable_structure_id.unwrap_or(INVALID_ID);
        xfer.xfer_object_id(&mut id)?;
        if xfer.mode() == XferMode::Load {
            c.portable_structure_id = (id != INVALID_ID).then_some(id);
        }
    }
    transport_contain(xfer, args, false)
}

/// `RiderChangeContain::xfer` version 1
/// (`Contain/RiderChangeContain.cpp:464-485`): the transport contain, then
/// the inherited `m_payloadCreated` again and the class's own
/// `m_extraSlotsInUse` and `m_frameExitNotBusy`, which nothing changes
/// from the constructor's 0 (the transport's own slots count the riders,
/// and the bike's door reservation is the transport's). Its
/// `m_scuttledOnFrame` is not saved; the extras keep it.
fn rider_change(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    transport_contain(xfer, args, true)?;
    xfer.xfer_bool(&mut transport_state(args)?.payload_created)?;
    let mut extra_slots_in_use = 0i32;
    xfer.xfer_int(&mut extra_slots_in_use)?;
    let mut frame_exit_not_busy = 0u32;
    xfer.xfer_unsigned_int(&mut frame_exit_not_busy)
}

/// A model condition mask as two halves.
fn xfer_u128(xfer: &mut dyn Xfer, bits: &mut u128) -> io::Result<()> {
    let mut halves = [(*bits >> 64) as u64 as i64, *bits as u64 as i64];
    for h in &mut halves {
        xfer.xfer_int64(h)?;
    }
    *bits = (u128::from(halves[0] as u64) << 64) | u128::from(halves[1] as u64);
    Ok(())
}

/// What a [`TransportContain`] keeps that its class's retail layout may
/// not: `m_loadSoundsEnabled` and `RiderChangeContain::m_containing`
/// (never saved), whether an upgrade let the passengers fire, an
/// overlord's redirection and a Helix's portable structure on the classes
/// that do not save them, and, for a garrison, whose `OpenContain` part
/// is its own state's, the transport fields it leaves unused. A bike's
/// `m_scuttledOnFrame` is its frame.
fn xfer_transport_extras(xfer: &mut dyn Xfer, c: &mut TransportContain) -> io::Result<()> {
    xfer.xfer_bool(&mut c.load_sounds_enabled)?;
    xfer.xfer_bool(&mut c.containing)?;
    xfer.xfer_bool(&mut c.passengers_allowed_to_fire_set)?;
    xfer.xfer_bool(&mut c.redirection_activated)?;
    let mut has_portable = c.portable_structure_id.is_some();
    xfer.xfer_bool(&mut has_portable)?;
    let mut portable = c.portable_structure_id.unwrap_or(INVALID_ID);
    xfer.xfer_object_id(&mut portable)?;
    c.portable_structure_id = has_portable.then_some(portable);
    xfer.xfer_bool(&mut c.payload_created)?;
    xfer.xfer_int(&mut c.extra_slots_in_use)?;
    xfer.xfer_unsigned_int(&mut c.frame_exit_not_busy)?;
    xfer.xfer_unsigned_int(&mut c.door_close_countdown)?;
    xfer.xfer_int(&mut c.which_exit_path)?;
    xfer_u128(xfer, &mut c.condition_state)
}

fn transport_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    xfer_transport_extras(xfer, transport_state(args)?)
}

fn garrison_state<'a>(args: &'a mut ModuleXferArgs<'_, '_>) -> io::Result<&'a mut GarrisonState> {
    match args.state() {
        ModuleState::Garrison(state) => Ok(state),
        _ => Err(invalid("a garrison contain module without its state")),
    }
}

/// `GarrisonContain::xfer` version 1 (`Contain/GarrisonContain.cpp:1801-1917`):
/// the open contain (the transport part's riders, with the garrison's own
/// door and art), the original team, `m_hideGarrisonedStateFromNonallies`,
/// each garrison point's data, the points in use, the points for each
/// damage state, whether they are loaded, and the exit rally point.
///
/// The port works out whether the garrison hides itself when asked
/// (`apparent_controlling_player`); the flag is written as that answer.
/// A point's last effect frame and gun barrel drawable are the client's: 0
/// and `INVALID_DRAWABLE_ID`. A load reads the flag and those past.
fn garrison(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let loading = xfer.mode() == XferMode::Load;
    let state = garrison_state(args)?.clone();
    let mut part = transport_part(args, &state.contain, false);
    part.door_close_countdown = state.door_close_countdown;
    part.condition_state = state.condition_state;
    // `GarrisonContain::isPassengerAllowedToFire` answers for itself; the
    // member is `OpenContain`'s.
    part.passenger_allowed_to_fire =
        open_data(args)?.passengers_allowed_to_fire || state.contain.passengers_allowed_to_fire_set;
    let contained = &state.contain.contained;
    let mut hide = !contained.is_empty()
        && state.contain.stealth_units_contained == contained.len() as i32
        && contained
            .first()
            .is_some_and(|&first| args.list.objects[first].status & OBJECT_STATUS_DETECTED == 0);
    open_contain(xfer, args, &mut part)?;
    if loading {
        let riders = find_all(args.list, &part.contained)?;
        let s = garrison_state(args)?;
        apply_transport_part(&mut s.contain, &part, riders);
        s.door_close_countdown = part.door_close_countdown;
        s.condition_state = part.condition_state;
    }
    let team = xfer_team(xfer, args, state.original_team, "GarrisonContain")?;
    xfer.xfer_bool(&mut hide)?;

    let mut count = MAX_GARRISON_POINTS as u16;
    xfer.xfer_unsigned_short(&mut count)?;
    let mut data = vec![None; MAX_GARRISON_POINTS];
    for i in 0..usize::from(count) {
        let point = state
            .points
            .as_ref()
            .and_then(|p| p.data.get(i).copied().flatten());
        let mut object = point.map_or(INVALID_ID, |p| p.object);
        let mut target = point.map_or(INVALID_ID, |p| p.target);
        let mut place_frame = point.map_or(0, |p| p.place_frame);
        let mut last_effect_frame = 0u32;
        let mut effect = 0u32;
        xfer.xfer_object_id(&mut object)?;
        xfer.xfer_object_id(&mut target)?;
        xfer.xfer_unsigned_int(&mut place_frame)?;
        xfer.xfer_unsigned_int(&mut last_effect_frame)?;
        xfer.xfer_drawable_id(&mut effect)?;
        let default = object == INVALID_ID && target == INVALID_ID && place_frame == 0;
        if let Some(slot) = data.get_mut(i).filter(|_| !default) {
            if loading && object != INVALID_ID && args.list.find(object).is_none() {
                return Err(invalid(
                    "GarrisonContain::loadPostProcess - Unable to find object for point data",
                ));
            }
            *slot = Some(GarrisonPoint {
                object,
                target,
                place_frame,
            });
        }
    }
    let mut in_use = state.points.as_ref().map_or(0, |p| p.in_use as i32);
    xfer.xfer_int(&mut in_use)?;
    let mut positions: [Vec<[f32; 3]>; MAX_GARRISON_POINT_CONDITIONS] = Default::default();
    for (condition, slot) in positions.iter_mut().enumerate() {
        for i in 0..MAX_GARRISON_POINTS {
            let [x, y, z] = state
                .points
                .as_ref()
                .and_then(|p| p.positions[condition].get(i).copied())
                .unwrap_or([0.0; 3]);
            let mut c = Coord3D { x, y, z };
            xfer.xfer_coord3d(&mut c)?;
            slot.push([c.x, c.y, c.z]);
        }
    }
    let mut initialized = state.points.is_some();
    xfer.xfer_bool(&mut initialized)?;
    let s = garrison_state(args)?;
    xfer.xfer_bool(&mut s.rally_valid)?;
    let [x, y, z] = s.exit_rally_point;
    let mut rally = Coord3D { x, y, z };
    xfer.xfer_coord3d(&mut rally)?;
    if loading {
        s.exit_rally_point = [rally.x, rally.y, rally.z];
        s.original_team = team;
        s.points = initialized.then(|| {
            Box::new(GarrisonPoints {
                positions,
                data,
                in_use: in_use.max(0) as usize,
            })
        });
    }
    Ok(())
}

/// The garrison's transport extras, then what retail's layout leaves out:
/// the station points (`m_stationPointList`, which retail finds again in
/// the art), whether they are loaded, `m_evacDisposition`, and which
/// garrison points hold data (a point the port holds with no object).
fn garrison_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let s = garrison_state(args)?;
    xfer_transport_extras(xfer, &mut s.contain)?;
    let mut count = s.stations.len() as u32;
    xfer.xfer_unsigned_int(&mut count)?;
    if xfer.mode() == XferMode::Load {
        s.stations = vec![([0.0; 3], INVALID_ID); count as usize];
    }
    for (position, occupant) in &mut s.stations {
        for c in position.iter_mut() {
            xfer.xfer_real(c)?;
        }
        xfer.xfer_object_id(occupant)?;
    }
    xfer.xfer_bool(&mut s.stations_loaded)?;
    xfer.xfer_int(&mut s.evac_disposition)?;
    if let Some(points) = s.points.as_deref_mut() {
        let mut held = points
            .data
            .iter()
            .enumerate()
            .filter(|(_, d)| d.is_some())
            .fold(0u64, |mask, (i, _)| mask | 1 << i) as i64;
        xfer.xfer_int64(&mut held)?;
        for (i, d) in points.data.iter_mut().enumerate() {
            if held as u64 & (1 << i) == 0 {
                *d = None;
            } else if d.is_none() {
                *d = Some(GarrisonPoint {
                    object: INVALID_ID,
                    target: INVALID_ID,
                    place_frame: 0,
                });
            }
        }
    }
    Ok(())
}

/// `ParachuteContain::xfer` version 1 (`Contain/ParachuteContain.cpp:715-781`):
/// the open contain, whose one rider is the chute's, then the chute's
/// fall. The sway bones and offsets and the chute's attach offset are the
/// client's sway, which the port does not work out: the constructor's
/// zeros, ignored on a load. The door never opens.
fn parachute(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let ModuleState::ParachuteContain(chute) = args.state() else {
        return Err(invalid("a parachute contain module without its state"));
    };
    let rider = chute.rider;
    let condition_state = chute.condition_state;
    let riders: Vec<usize> = rider.into_iter().collect();
    let mut part = derived_part(args, &riders, 0)?;
    part.condition_state = condition_state;
    open_contain(xfer, args, &mut part)?;
    let loading = xfer.mode() == XferMode::Load;
    let rider = if loading {
        let riders = find_all(args.list, &part.contained)?;
        if riders.len() > 1 {
            return Err(invalid("a parachute with more than one rider"));
        }
        riders.first().copied()
    } else {
        rider
    };
    let ModuleState::ParachuteContain(chute) = args.state() else {
        unreachable!("a parachute's state");
    };
    if loading {
        chute.rider = rider;
        chute.condition_state = part.condition_state;
    }
    xfer.xfer_real(&mut chute.pitch)?;
    xfer.xfer_real(&mut chute.roll)?;
    xfer.xfer_real(&mut chute.pitch_rate)?;
    xfer.xfer_real(&mut chute.roll_rate)?;
    xfer.xfer_real(&mut chute.start_z)?;
    let mut landing_override_set = chute.landing_override.is_some();
    xfer.xfer_bool(&mut landing_override_set)?;
    let mut landing_override = chute.landing_override.unwrap_or([0.0; 3]);
    xfer_coord(xfer, &mut landing_override)?;
    chute.landing_override = landing_override_set.then_some(landing_override);
    // m_riderAttachBone, m_riderSwayBone, m_paraAttachBone,
    // m_paraSwayBone, m_riderAttachOffset, m_riderSwayOffset,
    // m_paraAttachOffset and m_paraSwayOffset.
    xfer_coord(xfer, &mut chute.rider_attach_bone)?;
    xfer_coord(xfer, &mut [0.0; 3])?;
    xfer_coord(xfer, &mut chute.para_attach_bone)?;
    xfer_coord(xfer, &mut [0.0; 3])?;
    xfer_coord(xfer, &mut chute.rider_attach_offset)?;
    for _ in 0..3 {
        xfer_coord(xfer, &mut [0.0; 3])?;
    }
    xfer.xfer_bool(&mut chute.need_to_update_rider_bones)?;
    xfer.xfer_bool(&mut chute.need_to_update_para_bones)?;
    xfer.xfer_bool(&mut chute.opened)
}

/// A `Coord3D` held as an array.
fn xfer_coord(xfer: &mut dyn Xfer, c: &mut [f32; 3]) -> io::Result<()> {
    let [x, y, z] = *c;
    let mut coord = Coord3D { x, y, z };
    xfer.xfer_coord3d(&mut coord)?;
    *c = [coord.x, coord.y, coord.z];
    Ok(())
}
