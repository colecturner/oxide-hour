//! `ParkingPlaceBehavior` (ParkingPlaceBehavior.cpp), an airfield's spaces
//! and runways: which jet holds which, kept clear of the dead, the jets it
//! heals, and the door its production exit reserves. Leaving a factory by
//! those doors is not wired here; defecting with the airfield is in
//! `capture`.

use crate::art::{
    model_condition, object_transform, pristine_bone_transforms_for_condition, Matrix3D,
};
use crate::module::{ModuleState, ParkingPlace, ParkingRunway, ParkingSpace};
use crate::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::production::set_hold_door_open;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::module_data;
use oxide_hour_data::module::{ModuleData, ParkingPlaceBehaviorModuleData};
use std::io;

const OBJECT_STATUS_SOLD: u128 = 1 << 19;
const OBJECT_STATUS_DECK_HEIGHT_OFFSET: u128 = 1 << 29;
/// `HEAL_RATE_FRAMES`, a fifth of a second.
const HEAL_RATE_FRAMES: u32 = 6;
/// `APPROACH_DIST`, in runway lengths past its end.
const APPROACH_DIST: f32 = 0.75;

/// `ExitDoorType`'s values for this behavior: a space's door, or that the
/// exit needs no door (`DOOR_NONE_NEEDED`) or found none free
/// (`DOOR_NONE_AVAILABLE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParkingExitDoor {
    Door(usize),
    NoneNeeded,
    NoneAvailable,
}

/// `ParkingPlaceBehaviorInterface::PPInfo`, so far as it is read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PpInfo {
    pub parking_space: [f32; 3],
    pub parking_orientation: f32,
    pub runway_prep: [f32; 3],
    pub runway_start: [f32; 3],
    pub runway_end: [f32; 3],
    pub runway_approach: [f32; 3],
    pub runway_exit: [f32; 3],
    pub runway_takeoff_dist: f32,
}

fn state(list: &mut ObjectList, object: usize, module: usize) -> &mut ParkingPlace {
    match &mut list.objects[object].modules[module].state {
        ModuleState::ParkingPlace(state) => state,
        _ => unreachable!("a parking place"),
    }
}

fn state_ref(list: &ObjectList, object: usize, module: usize) -> &ParkingPlace {
    match &list.objects[object].modules[module].state {
        ModuleState::ParkingPlace(state) => state,
        _ => unreachable!("a parking place"),
    }
}

fn data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
) -> &'a ParkingPlaceBehaviorModuleData {
    match module_data(list, ctx, object, module) {
        Some(ModuleData::ParkingPlaceBehavior(d)) => d,
        _ => unreachable!("a parking place's data"),
    }
}

/// `Object::getSingleLogicalBonePosition` with its transform's
/// `Get_Z_Rotation`: the art's bone of that name through the object's
/// transform, else the object's position and transform.
pub(crate) fn bone_position_and_angle(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    name: &[u8],
) -> io::Result<([f32; 3], f32)> {
    let condition = model_condition(list, ctx, object)?;
    bone_position_and_angle_for(list, ctx, object, condition, name)
}

/// [`bone_position_and_angle`] with the drawable's condition flags set to
/// `condition`.
fn bone_position_and_angle_for(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    condition: u128,
    name: &[u8],
) -> io::Result<([f32; 3], f32)> {
    let bones = pristine_bone_transforms_for_condition(list, ctx, object, condition, name, 0, 1)?;
    let transform = object_transform(list, object);
    Ok(match bones.first() {
        Some(bone) => {
            // `Drawable::convertBonePosToWorldPos(position, transform,
            // position, transform)`: the transform is its inlined `mul`, on
            // the x87; the position is its point branch, which pushes the
            // bone's pristine position through the drawable's transform in
            // that function's own summation order.
            let world = Matrix3D::multiply_retail_x87(&transform, bone);
            let position = transform.bone_pos_to_world_retail(bone.translation());
            (position, world.z_rotation())
        }
        None => (list.objects[object].position, transform.z_rotation()),
    })
}

/// `buildInfo`: none while the airfield is under construction or sold.
/// Its spaces go by row, then runway, each on its bones, with a door each;
/// its runways, if it has them, are a column each.
pub(crate) fn build_info(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let condition = model_condition(list, ctx, object)?;
    build_info_for_condition(list, ctx, object, module, condition)
}

/// `buildInfo` as `ParkingPlaceBehavior::xfer` calls it on a load. The
/// object was just made and its drawable not yet loaded (the game client's
/// block comes after the logic's), and `ActiveBody::xfer` restores the
/// damage state without telling the drawable, so the bones are those of a
/// new drawable's conditions, only the forced time of day and weather,
/// even for a damaged airfield whose damaged model moves them.
pub fn build_info_on_load(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let condition = list.objects[object].time_and_weather;
    build_info_for_condition(list, ctx, object, module, condition)
}

fn build_info_for_condition(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    condition: u128,
) -> io::Result<()> {
    if state_ref(list, object, module).got_info {
        return Ok(());
    }
    if list.objects[object].status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0 {
        return Ok(());
    }
    let d = data(list, ctx, object, module);
    let mut spaces = Vec::new();
    let mut door = 0;
    for row in 1..=d.num_rows.max(0) {
        for col in 1..=d.num_cols.max(0) {
            let hangar = format!("Runway{col}Park{row}Han");
            let (hangar_start, hangar_start_orient) =
                bone_position_and_angle_for(list, ctx, object, condition, hangar.as_bytes())?;
            let parking = format!("Runway{col}Parking{row}");
            let (location, orientation) =
                bone_position_and_angle_for(list, ctx, object, condition, parking.as_bytes())?;
            let prep = format!("Runway{col}Prep{row}");
            let (prep, _) =
                bone_position_and_angle_for(list, ctx, object, condition, prep.as_bytes())?;
            spaces.push(ParkingSpace {
                hangar_start,
                hangar_start_orient,
                location,
                orientation,
                prep,
                runway: (col - 1) as usize,
                door,
                object_in_space: INVALID_ID,
                reserved_for_exit: false,
            });
            set_hold_door_open(list, ctx, object, door, false);
            door += 1;
        }
    }
    let mut runways = Vec::new();
    if d.has_runways {
        for col in 1..=d.num_cols.max(0) {
            let start = format!("RunwayStart{col}");
            let (start, _) =
                bone_position_and_angle_for(list, ctx, object, condition, start.as_bytes())?;
            let end = format!("RunwayEnd{col}");
            let (end, _) =
                bone_position_and_angle_for(list, ctx, object, condition, end.as_bytes())?;
            runways.push(ParkingRunway {
                start,
                end,
                in_use_by: INVALID_ID,
                next_in_line_for_takeoff: INVALID_ID,
                was_in_line: false,
            });
        }
    }
    let state = state(list, object, module);
    state.spaces = spaces;
    state.runways = runways;
    state.got_info = true;
    Ok(())
}

fn is_gone(list: &ObjectList, id: ObjectId) -> bool {
    list.find(id)
        .is_none_or(|o| list.objects[o].effectively_dead)
}

/// `ParkingPlaceBehaviorInterface::shouldReserveDoorWhenQueued`: a unit
/// produced at a helipad lands on its pad rather than taking a space.
pub(crate) fn should_reserve_door_when_queued(ctx: &NewObjectContext<'_>, unit: usize) -> bool {
    !kind_of!(&ctx.things.templates[unit], "PRODUCED_AT_HELIPAD")
}

/// `ParkingPlaceBehaviorInterface::hasAvailableSpaceFor`: false until the
/// info is built; a helipad unit needs no space. Otherwise a space is free
/// when its occupant is missing or effectively dead and no exit reserves
/// it. As the original's const query notes, the dead are only peeked at
/// here, never purged.
pub(crate) fn has_available_space_for(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    unit: usize,
) -> bool {
    let state = state_ref(list, object, module);
    if !state.got_info {
        return false;
    }
    if kind_of!(&ctx.things.templates[unit], "PRODUCED_AT_HELIPAD") {
        return true;
    }
    state.spaces.iter().any(|space| {
        let mut id = space.object_in_space;
        if id != INVALID_ID && is_gone(list, id) {
            id = INVALID_ID;
        }
        id == INVALID_ID && !space.reserved_for_exit
    })
}

/// `resetWakeFrame`.
fn reset_wake_frame(state: &mut ParkingPlace, now: u32) {
    state.next_heal_frame = if state.healing.is_empty() {
        UPDATE_SLEEP_FOREVER
    } else {
        now + HEAL_RATE_FRAMES
    };
}

/// `purgeDead`, with `buildInfo` first: the dead hold no space, runway or
/// place in line, and are not healed.
pub(crate) fn purge_dead(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    build_info(list, ctx, object, module)?;
    for i in 0..state_ref(list, object, module).spaces.len() {
        let space = &state_ref(list, object, module).spaces[i];
        let (id, door) = (space.object_in_space, space.door);
        if id != INVALID_ID && is_gone(list, id) {
            let space = &mut state(list, object, module).spaces[i];
            space.object_in_space = INVALID_ID;
            space.reserved_for_exit = false;
            set_hold_door_open(list, ctx, object, door, false);
        }
    }
    for i in 0..state_ref(list, object, module).runways.len() {
        let runway = &state_ref(list, object, module).runways[i];
        let (user, next) = (runway.in_use_by, runway.next_in_line_for_takeoff);
        if user != INVALID_ID && is_gone(list, user) {
            let runway = &mut state(list, object, module).runways[i];
            runway.in_use_by = INVALID_ID;
            runway.was_in_line = false;
        }
        if next != INVALID_ID && is_gone(list, next) {
            state(list, object, module).runways[i].next_in_line_for_takeoff = INVALID_ID;
        }
    }
    let healing = state_ref(list, object, module).healing.clone();
    let alive: Vec<ObjectId> = healing
        .iter()
        .copied()
        .filter(|&id| !is_gone(list, id))
        .collect();
    if alive.len() != healing.len() {
        let state = state(list, object, module);
        state.healing = alive;
        reset_wake_frame(state, ctx.frame);
    }
    Ok(())
}

/// `reserveDoorForExit`: the dead go first, a unit produced at a helipad
/// needs no space, and otherwise the first empty, unreserved space is held
/// for the exit (not for the unit, which is `exitObjectViaDoor`'s job) and
/// its door returned. No free space is `DOOR_NONE_AVAILABLE`.
pub fn reserve_door_for_exit(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    unit: usize,
) -> io::Result<ParkingExitDoor> {
    build_info(list, ctx, object, module)?;
    purge_dead(list, ctx, object, module)?;
    if kind_of!(&ctx.things.templates[unit], "PRODUCED_AT_HELIPAD") {
        return Ok(ParkingExitDoor::NoneNeeded);
    }
    let state = state(list, object, module);
    if !state.got_info {
        return Ok(ParkingExitDoor::NoneAvailable);
    }
    let Some(space) = state
        .spaces
        .iter_mut()
        .find(|s| s.object_in_space == INVALID_ID && !s.reserved_for_exit)
    else {
        return Ok(ParkingExitDoor::NoneAvailable);
    };
    space.object_in_space = INVALID_ID;
    space.reserved_for_exit = true;
    Ok(ParkingExitDoor::Door(space.door))
}

/// `unreserveDoorForExit`: the space with that door is empty and
/// unreserved again. `DOOR_NONE_NEEDED` was never reserved. A door no
/// space has, as the original notes with a debug crash, does nothing.
pub fn unreserve_door_for_exit(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    door: ParkingExitDoor,
) {
    let ParkingExitDoor::Door(door) = door else {
        return;
    };
    if let Some(space) = state(list, object, module)
        .spaces
        .iter_mut()
        .find(|space| space.door == door)
    {
        space.object_in_space = INVALID_ID;
        space.reserved_for_exit = false;
    }
}

/// `getSingleLogicalBonePosition`'s world position for `HeliPark01`, or
/// none when the art has no such bone (the original returns false, having
/// left the caller's position at the object's).
fn helipark_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<Option<[f32; 3]>> {
    let bones = crate::art::pristine_bone_transforms(list, ctx, object, b"HeliPark01", 0, 1)?;
    Ok(bones
        .first()
        .map(|bone| object_transform(list, object).bone_pos_to_world_retail(bone.translation())))
}

/// `getExitPosition`: the helipad's creation point, `HeliPark01` in the
/// world. The behavior has no state to read here.
pub fn get_exit_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    _module: usize,
) -> io::Result<Option<[f32; 3]>> {
    helipark_position(list, ctx, object)
}

/// `getNaturalRallyPoint`: the same bone; the original ignores `offset`.
pub fn get_natural_rally_point(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    _module: usize,
    _offset: bool,
) -> io::Result<Option<[f32; 3]>> {
    helipark_position(list, ctx, object)
}

/// `Object::getObjectExitInterface`: the first behavior module with an
/// update exit, in `m_behaviors` order.
pub(crate) fn exit_interface_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(
                ModuleData::DefaultProductionExitUpdate(_)
                    | ModuleData::QueueProductionExitUpdate(_)
                    | ModuleData::SupplyCenterProductionExitUpdate(_)
                    | ModuleData::SpawnPointProductionExitUpdate(_)
                    | ModuleData::ParkingPlaceBehavior(_)
                    | ModuleData::FlightDeckBehavior(_)
            )
        )
    })
}

/// Whether the exit interface keeps `m_rallyPoint`. `FlightDeckBehavior`
/// and `SpawnPointProductionExitUpdate` have empty setters.
fn exit_keeps_rally(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    matches!(
        module_data(list, ctx, object, module),
        Some(
            ModuleData::DefaultProductionExitUpdate(_)
                | ModuleData::QueueProductionExitUpdate(_)
                | ModuleData::SupplyCenterProductionExitUpdate(_)
                | ModuleData::ParkingPlaceBehavior(_)
        )
    )
}

/// `Object::getObjectExitInterface`'s module: the first behavior's update
/// exit interface, else the contain module's (`OpenContain` is its own
/// `getContainExitInterface`, reference/ea-Object.cpp:2559-2582), and
/// whether it keeps `m_rallyPoint` (reference/ea-OpenContain.cpp:1509-1513).
fn rally_exit_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<(usize, bool)> {
    if let Some(module) = exit_interface_module(list, ctx, object) {
        return Some((module, exit_keeps_rally(list, ctx, object, module)));
    }
    crate::contain::contain_module_index(list, ctx, object).map(|module| (module, true))
}

/// `ExitInterface::setRallyPoint`: the object's exit interface stores the
/// point. A `FlightDeckBehavior` or `SpawnPointProductionExitUpdate` exit
/// has an empty setter and stores nothing; with no update exit, the
/// contain's `OpenContain::setRallyPoint` keeps it for its exit paths.
pub fn set_rally_point(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    point: [f32; 3],
) -> bool {
    let Some((module, keeps)) = rally_exit_module(list, ctx, object) else {
        return false;
    };
    if !keeps {
        return false;
    }
    list.objects[object].modules[module].rally_point = Some(point);
    true
}

/// `ExitInterface::getRallyPoint`: the object's exit interface's point,
/// if it has one.
pub fn get_rally_point(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<[f32; 3]> {
    let (module, _) = rally_exit_module(list, ctx, object)?;
    list.objects[object].modules[module].rally_point
}

/// `hasReservedSpace`.
pub(crate) fn has_reserved_space(
    list: &ObjectList,
    object: usize,
    module: usize,
    id: ObjectId,
) -> bool {
    let state = state_ref(list, object, module);
    state.got_info
        && id != INVALID_ID
        && state.spaces.iter().any(|space| space.object_in_space == id)
}

/// `reserveSpace`'s first part, for what `findSuitableAirfield` asks while
/// the search holds the list: whether there is a space to be had.
pub(crate) fn can_reserve_space(
    list: &ObjectList,
    object: usize,
    module: usize,
    id: ObjectId,
) -> bool {
    state_ref(list, object, module).spaces.iter().any(|space| {
        space.object_in_space == id
            || (space.object_in_space == INVALID_ID && !space.reserved_for_exit)
    })
}

/// `reserveSpace`: the unit's own space, or else the first empty one (none
/// gives `None`). It holds the space from now on, with a deck height
/// status on a landing deck and the space's door held open. The info has
/// the parking space offset along its orientation.
pub(crate) fn reserve_space(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: ObjectId,
    parking_offset: f32,
) -> io::Result<Option<PpInfo>> {
    purge_dead(list, ctx, object, module)?;
    let spaces = &state_ref(list, object, module).spaces;
    let index = spaces
        .iter()
        .position(|space| id != INVALID_ID && space.object_in_space == id)
        .or_else(|| {
            spaces
                .iter()
                .position(|s| s.object_in_space == INVALID_ID && !s.reserved_for_exit)
        });
    let Some(index) = index else {
        return Ok(None);
    };
    let space = &mut state(list, object, module).spaces[index];
    space.object_in_space = id;
    space.reserved_for_exit = false;
    let (door, orientation) = (space.door, space.orientation);
    if data(list, ctx, object, module).landing_deck_height_offset != 0.0 {
        if let Some(jet) = list.find(id) {
            list.objects[jet].status |= OBJECT_STATUS_DECK_HEIGHT_OFFSET;
        }
    }
    let mut info = calc_pp_info(list, ctx, object, module, id).expect("the space just reserved");
    if parking_offset != 0.0 {
        info.parking_space[0] += oxide_hour_core::fast_math::x87_mul_ext(
            parking_offset,
            oxide_hour_core::fast_math::x87_sin_cos_ext(orientation).1,
        );
        info.parking_space[1] += oxide_hour_core::fast_math::x87_mul_ext(
            parking_offset,
            oxide_hour_core::fast_math::x87_sin_cos_ext(orientation).0,
        );
    }
    set_hold_door_open(list, ctx, object, door, true);
    Ok(Some(info))
}

/// `calcPPInfo`: the unit's space and runway, if it holds a space. The
/// original reads past the end of an airfield with no runways, whose jets
/// have no use for them; here they are at the origin. The approach is
/// three quarters of the runway beyond its end, at the approach height. A
/// jet that was next in line starts at its space's prep point, already in
/// the queue.
pub(crate) fn calc_pp_info(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: ObjectId,
) -> Option<PpInfo> {
    let state = state_ref(list, object, module);
    if !state.got_info || id == INVALID_ID {
        return None;
    }
    let space = state.spaces.iter().find(|s| s.object_in_space == id)?;
    let d = data(list, ctx, object, module);
    let (start, end) = state
        .runways
        .get(space.runway)
        .map_or(([0.0; 3], [0.0; 3]), |r| (r.start, r.end));
    let mut approach = end;
    approach[0] += (end[0] - start[0]) * APPROACH_DIST;
    approach[1] += (end[1] - start[1]) * APPROACH_DIST;
    approach[2] = end[2] + d.approach_height + d.landing_deck_height_offset;
    let vector = [start[0] - end[0], start[1] - end[1], start[2] - end[2]];
    let mut info = PpInfo {
        parking_space: if d.park_in_hangars {
            space.hangar_start
        } else {
            space.location
        },
        parking_orientation: if d.park_in_hangars {
            space.hangar_start_orient
        } else {
            space.orientation
        },
        runway_prep: space.prep,
        runway_start: start,
        runway_end: end,
        runway_approach: approach,
        runway_exit: approach,
        // `vector.length()` as retail inlines it (VA 0x66ea4d-0x66ea63):
        // `z*z + y*y`, then `x*x`.
        runway_takeoff_dist: ((vector[2] * vector[2] + vector[1] * vector[1])
            + vector[0] * vector[0])
            .sqrt(),
    };
    if let Some(runway) = state.runways.iter().find(|r| r.in_use_by == id) {
        if runway.was_in_line {
            info.runway_start = info.runway_prep;
        }
    }
    Some(info)
}

/// `releaseSpace`: the space and its door go free, and the unit loses its
/// deck height status.
pub(crate) fn release_space(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: ObjectId,
) -> io::Result<()> {
    purge_dead(list, ctx, object, module)?;
    let found = state(list, object, module)
        .spaces
        .iter_mut()
        .find(|space| space.object_in_space == id);
    if let Some(space) = found {
        space.object_in_space = INVALID_ID;
        space.reserved_for_exit = false;
        let door = space.door;
        set_hold_door_open(list, ctx, object, door, false);
    }
    if let Some(jet) = list.find(id) {
        list.objects[jet].status &= !OBJECT_STATUS_DECK_HEIGHT_OFFSET;
    }
    Ok(())
}

/// `getRunwayCount`.
pub(crate) fn runway_count(list: &ObjectList, object: usize, module: usize) -> usize {
    state_ref(list, object, module).runways.len()
}

/// `getRunwayReservation`.
pub(crate) fn runway_reservation(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    runway: usize,
) -> io::Result<ObjectId> {
    purge_dead(list, ctx, object, module)?;
    Ok(state_ref(list, object, module).runways[runway].in_use_by)
}

/// `transferRunwayReservationToNextInLineForTakeoff`.
pub(crate) fn transfer_runway_reservation(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: ObjectId,
) -> io::Result<()> {
    purge_dead(list, ctx, object, module)?;
    let found = state(list, object, module)
        .runways
        .iter_mut()
        .find(|runway| runway.in_use_by == id);
    if let Some(runway) = found {
        if runway.next_in_line_for_takeoff != INVALID_ID {
            runway.in_use_by = runway.next_in_line_for_takeoff;
            runway.was_in_line = true;
            runway.next_in_line_for_takeoff = INVALID_ID;
        }
    }
    Ok(())
}

/// `reserveRunway`, the retail way (with no postponing of upper spaces):
/// only a unit with a space may. Already its own, or free, it is the
/// unit's. A unit taking off with a runway in use may be next in line,
/// which is still a refusal.
pub(crate) fn reserve_runway(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: ObjectId,
    for_landing: bool,
) -> io::Result<bool> {
    purge_dead(list, ctx, object, module)?;
    let state = state(list, object, module);
    let Some(runway) = state
        .spaces
        .iter()
        .find(|space| space.object_in_space == id)
        .map(|space| space.runway)
    else {
        return Ok(false);
    };
    let info = &mut state.runways[runway];
    if info.in_use_by == id {
        return Ok(true);
    }
    if info.in_use_by == INVALID_ID {
        info.in_use_by = id;
        if info.next_in_line_for_takeoff == id {
            info.next_in_line_for_takeoff = INVALID_ID;
            info.was_in_line = true;
        } else {
            info.was_in_line = false;
        }
        return Ok(true);
    }
    if !for_landing && info.next_in_line_for_takeoff == INVALID_ID {
        info.next_in_line_for_takeoff = id;
    }
    Ok(false)
}

/// `releaseRunway`.
pub(crate) fn release_runway(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: ObjectId,
) -> io::Result<()> {
    purge_dead(list, ctx, object, module)?;
    for runway in &mut state(list, object, module).runways {
        if runway.in_use_by == id {
            runway.in_use_by = INVALID_ID;
            runway.was_in_line = false;
        }
        if runway.next_in_line_for_takeoff == id {
            runway.next_in_line_for_takeoff = INVALID_ID;
        }
    }
    Ok(())
}

/// `setHealee`.
pub(crate) fn set_healee(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    id: ObjectId,
    add: bool,
    now: u32,
) {
    let state = state(list, object, module);
    if add {
        if !state.healing.contains(&id) {
            state.healing.push(id);
            reset_wake_frame(state, now);
        }
    } else if state.healing.contains(&id) {
        state.healing.retain(|&healee| healee != id);
        reset_wake_frame(state, now);
    }
}

/// `killAllParkedUnits`, as it dies: those with a space, but for any in
/// the air and not taking off or landing.
pub(crate) fn kill_all_parked_units(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    purge_dead(list, ctx, object, module)?;
    let parked: Vec<ObjectId> = state_ref(list, object, module)
        .spaces
        .iter()
        .map(|space| space.object_in_space)
        .collect();
    for id in parked {
        let Some(jet) = list.find(id) else {
            continue;
        };
        if list.objects[jet].effectively_dead {
            continue;
        }
        if crate::ai::height_above_terrain(list, ctx, jet)? > 0.0
            && !crate::ai::jet::is_takeoff_or_landing_in_progress(list, jet)
        {
            continue;
        }
        crate::death::kill(list, ctx, jet)?;
    }
    purge_dead(list, ctx, object, module)
}

/// `update`, every frame: keeps its info built and clear of the dead, for
/// the client to read, and heals those due.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &ParkingPlaceBehaviorModuleData,
) -> io::Result<u32> {
    purge_dead(list, ctx, object, module)?;
    let now = ctx.frame;
    if now >= state_ref(list, object, module).next_heal_frame {
        state(list, object, module).next_heal_frame = now + HEAL_RATE_FRAMES;
        // `HEAL_RATE_FRAMES * healAmount * SECONDS_PER_LOGICFRAME_REAL` in
        // the source; retail multiplies the frame time by the amount first,
        // then by the rate (0x67124f-0x671271).
        let amount = (1.0 / 30.0) * d.heal_amount * HEAL_RATE_FRAMES as f32;
        for id in state_ref(list, object, module).healing.clone() {
            if let Some(healee) = list.find(id) {
                crate::body::attempt_healing(list, ctx, healee, amount, Some(object))?;
            }
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}
