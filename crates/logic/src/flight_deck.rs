//! `FlightDeckBehavior` (FlightDeckBehavior.cpp), an aircraft carrier's
//! AI module: its first update parks its jets on the deck's spaces, and
//! every update keeps its spaces free of the dead, moves idle jets up to
//! empty front spaces, replaces lost jets and launches them on orders.
//! Its own AI is a stump: the base AI update never runs.

use crate::ai::{ai, ai_mut, OBJECT_STATUS_AIRBORNE_TARGET};
use crate::module::{AiCommand, FlightDeck, FlightDeckRunway, FlightDeckSpace};
use crate::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::parking_place::{bone_position_and_angle, PpInfo};
use crate::pathfind::ai_module;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::controlling_player;
use iron_dunes_data::module::{FlightDeckBehaviorModuleData, ModuleData};
use std::io;

const OBJECT_STATUS_NO_ATTACK: u128 = 1 << 6;
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
const OBJECT_STATUS_DECK_HEIGHT_OFFSET: u128 = 1 << 29;
/// `HEAL_RATE_FRAMES`, a fifth of a second.
const HEAL_RATE_FRAMES: u32 = 6;

fn deck(list: &mut ObjectList, object: usize, module: usize) -> &mut FlightDeck {
    ai_mut(list, object, module)
        .flight_deck
        .as_mut()
        .expect("a flight deck's state")
}

fn deck_ref(list: &ObjectList, object: usize, module: usize) -> &FlightDeck {
    ai(list, object, module)
        .flight_deck
        .as_ref()
        .expect("a flight deck's state")
}

/// `FlightDeckBehavior::buildInfo`, making its jets: none while the
/// carrier is under construction or sold. Its spaces go by row, then
/// runway (runway 1 space 1, runway 2 space 1, runway 1 space 2...),
/// each at its runway's space bone of that row, with the bone's angle.
/// The original's loop steps its bone iterator `row` times whatever the
/// bones listed, so a runway with fewer spaces reads past the list, an
/// undefined name. The port chooses the failed-lookup fallback for those
/// rows: the carrier's own position and transform. For each space, if the
/// payload's template exists, a jet joins the controlling player's
/// default team, produced by the carrier, with its deck height status,
/// placed and turned to the space, and the space is its. Then each runway's
/// bones: its takeoff and landing strips, its taxi points, and its creation
/// points, of which the first says how a replacement faces.
fn build_info(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FlightDeckBehaviorModuleData,
) -> io::Result<()> {
    if deck(list, object, module).got_info {
        return Ok(());
    }
    let payload = ctx.things.find_index(&data.thing_template_name);
    deck(list, object, module).has_payload = payload.is_some();
    let status = list.objects[object].status;
    if status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0 {
        return Ok(());
    }
    let mut spaces = Vec::new();
    for row in 0..data.num_rows.max(0) as usize {
        for col in 0..data.num_cols.max(0) as usize {
            // A missing row has no bone name; the original's undefined read
            // falls back to the carrier's position and transform.
            let bone = data.runway_info[col]
                .spaces_bone_names
                .get(row)
                .map_or(&[][..], Vec::as_slice);
            let (prep, orientation) = bone_position_and_angle(list, ctx, object, bone)?;
            let mut space = FlightDeckSpace {
                prep,
                orientation,
                runway: col,
                object_in_space: INVALID_ID,
            };
            if let Some(template) = payload {
                let player = controlling_player(list, ctx, object);
                let Some(team) = ctx.players.players[player].default_team else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "a flight deck's player has no default team",
                    ));
                };
                let jet = new_object(list, ctx, template, Some(team), 0)?;
                list.objects[jet].producer = list.objects[object].id;
                list.objects[jet].status |= OBJECT_STATUS_DECK_HEIGHT_OFFSET;
                set_position(list, ctx, jet, prep)?;
                set_orientation(list, ctx, jet, orientation)?;
                space.object_in_space = list.objects[jet].id;
            }
            spaces.push(space);
        }
    }
    let mut runways = Vec::new();
    for col in 0..data.num_cols.max(0) as usize {
        let info = &data.runway_info[col];
        let bone = |name: &[u8]| bone_position_and_angle(list, ctx, object, name);
        let mut creation = Vec::new();
        let mut start_orient = 0.0;
        for name in &info.creation_bone_names {
            let (pos, angle) = bone(name)?;
            if creation.is_empty() {
                start_orient = angle;
            }
            creation.push(pos);
        }
        runways.push(FlightDeckRunway {
            start: bone(&info.takeoff_bone_names[0])?.0,
            end: bone(&info.takeoff_bone_names[1])?.0,
            landing_start: bone(&info.landing_bone_names[0])?.0,
            landing_end: bone(&info.landing_bone_names[1])?.0,
            taxi: info
                .taxi_bone_names
                .iter()
                .map(|name| Ok(bone(name)?.0))
                .collect::<io::Result<_>>()?,
            creation,
            start_orient,
            in_use_by_for_takeoff: INVALID_ID,
            in_use_by_for_landing: INVALID_ID,
        });
    }
    let deck = deck(list, object, module);
    deck.spaces = spaces;
    deck.runways = runways;
    deck.got_info = true;
    Ok(())
}

/// A live jet's index, or none for no jet, a missing or an effectively
/// dead one.
fn live(list: &ObjectList, id: crate::object::ObjectId) -> Option<usize> {
    if id == INVALID_ID {
        return None;
    }
    list.find(id).filter(|&j| !list.objects[j].effectively_dead)
}

/// `FlightDeckBehaviorInterface::shouldReserveDoorWhenQueued`: a carrier
/// always reserves the one door its production uses.
pub(crate) fn should_reserve_door_when_queued() -> bool {
    true
}

/// `FlightDeckBehaviorInterface::hasAvailableSpaceFor`: false until the
/// deck's info is built; otherwise true when a space's occupant is missing
/// or effectively dead. As the original's const query notes, the dead are
/// only peeked at here, never purged.
pub(crate) fn has_available_space_for(list: &ObjectList, object: usize, module: usize) -> bool {
    let Some(deck) = ai(list, object, module).flight_deck.as_ref() else {
        return false;
    };
    deck.got_info
        && deck
            .spaces
            .iter()
            .any(|space| live(list, space.object_in_space).is_none())
}

/// `purgeDead`, of the spaces and of the runways' reservations.
fn purge_dead(list: &mut ObjectList, object: usize, module: usize) {
    for at in 0..deck(list, object, module).spaces.len() {
        let id = deck(list, object, module).spaces[at].object_in_space;
        if id != INVALID_ID && live(list, id).is_none() {
            deck(list, object, module).spaces[at].object_in_space = INVALID_ID;
        }
    }
    for at in 0..deck(list, object, module).runways.len() {
        let (takeoff, landing) = {
            let runway = &deck(list, object, module).runways[at];
            (runway.in_use_by_for_takeoff, runway.in_use_by_for_landing)
        };
        if takeoff != INVALID_ID && live(list, takeoff).is_none() {
            deck(list, object, module).runways[at].in_use_by_for_takeoff = INVALID_ID;
        }
        if landing != INVALID_ID && live(list, landing).is_none() {
            deck(list, object, module).runways[at].in_use_by_for_landing = INVALID_ID;
        }
    }
}

fn module_data_of<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
) -> &'a FlightDeckBehaviorModuleData {
    match crate::upgrade::module_data(list, ctx, object, module) {
        Some(ModuleData::FlightDeckBehavior(d)) => d,
        _ => unreachable!("a flight deck's data"),
    }
}

/// `calcPPInfo` of the jet's space. A jet holding any of the deck's runways
/// for takeoff starts from its prep point, but the takeoff distance stays
/// the bone runway start's to the end, as the original caches it first.
fn calc_pp_info(
    list: &mut ObjectList,
    data: &FlightDeckBehaviorModuleData,
    object: usize,
    module: usize,
    id: crate::object::ObjectId,
) -> Option<PpInfo> {
    const APPROACH_DIST: f32 = 0.75;
    let deck = deck(list, object, module);
    let space = deck.spaces.iter().find(|s| s.object_in_space == id)?;
    let runway = &deck.runways[space.runway];
    let (start, end, landing_start, landing_end) = (
        runway.start,
        runway.end,
        runway.landing_start,
        runway.landing_end,
    );
    let reserved_for_takeoff = deck
        .runways
        .iter()
        .any(|runway| runway.in_use_by_for_takeoff == id);
    let height = data.approach_height + data.landing_deck_height_offset;
    let delta = [0, 1, 2].map(|i| start[i] - end[i]);
    let mut info = PpInfo {
        parking_space: space.prep,
        parking_orientation: space.orientation,
        runway_prep: space.prep,
        runway_start: start,
        runway_end: end,
        runway_approach: [
            landing_start[0] + (landing_start[0] - landing_end[0]) * APPROACH_DIST,
            landing_start[1] + (landing_start[1] - landing_end[1]) * APPROACH_DIST,
            landing_start[2] + height,
        ],
        runway_exit: [
            end[0] + (end[0] - start[0]) * APPROACH_DIST,
            end[1] + (end[1] - start[1]) * APPROACH_DIST,
            end[2] + height,
        ],
        // `vector.length()` as retail inlines it (VA 0x671aba-0x671aca):
        // `z*z + y*y`, then `x*x`.
        runway_takeoff_dist: ((delta[2] * delta[2] + delta[1] * delta[1]) + delta[0] * delta[0])
            .sqrt(),
    };
    if reserved_for_takeoff {
        info.runway_start = info.runway_prep;
    }
    Some(info)
}

/// `FlightDeckBehavior::reserveSpace`: the jet's space, or the first empty
/// one, is its; on a deck with a height it stands at that height. Its info
/// is built first, so a jet asking before the deck's first update gets its
/// own space and the deck's payload jets.
pub(crate) fn reserve_space(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: crate::object::ObjectId,
    offset: f32,
) -> io::Result<Option<PpInfo>> {
    let data = module_data_of(list, ctx, object, module);
    build_info(list, ctx, object, module, data)?;
    purge_dead(list, object, module);
    let spaces = &mut deck(list, object, module).spaces;
    let space = spaces
        .iter()
        .position(|s| s.object_in_space == id)
        .or_else(|| spaces.iter().position(|s| s.object_in_space == INVALID_ID));
    let Some(space) = space else {
        return Ok(None);
    };
    spaces[space].object_in_space = id;
    let orientation = spaces[space].orientation;
    if data.landing_deck_height_offset != 0.0 {
        if let Some(jet) = list.find(id) {
            list.objects[jet].status |= OBJECT_STATUS_DECK_HEIGHT_OFFSET;
        }
    }
    let mut info = calc_pp_info(list, data, object, module, id);
    if let Some(info) = &mut info {
        if offset != 0.0 {
            info.parking_space[0] += iron_dunes_core::fast_math::x87_mul_ext(
                offset,
                iron_dunes_core::fast_math::x87_sin_cos_ext(orientation).1,
            );
            info.parking_space[1] += iron_dunes_core::fast_math::x87_mul_ext(
                offset,
                iron_dunes_core::fast_math::x87_sin_cos_ext(orientation).0,
            );
        }
    }
    Ok(info)
}

/// `getCreationLocations` of the jet's runway.
pub(crate) fn creation_locations(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    id: crate::object::ObjectId,
) -> Option<Vec<[f32; 3]>> {
    let deck = deck(list, object, module);
    let space = deck.spaces.iter().find(|s| s.object_in_space == id)?;
    Some(deck.runways[space.runway].creation.clone())
}

/// `getTaxiLocations`: the taxi bones of the runway the jet's space is on,
/// or none when it holds no space.
pub(crate) fn taxi_locations(
    list: &ObjectList,
    object: usize,
    module: usize,
    id: crate::object::ObjectId,
) -> Option<Vec<[f32; 3]>> {
    let deck = deck_ref(list, object, module);
    let space = deck.spaces.iter().find(|s| s.object_in_space == id)?;
    Some(deck.runways[space.runway].taxi.clone())
}

/// Where `calcBestParkingAssignment` sends a jet: whether it moves forward,
/// and the prep point it heads to (its own when it does not).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BestParkingAssignment {
    pub promoted: bool,
    pub pos: [f32; 3],
}

/// `FlightDeckBehavior::calcBestParkingAssignment`: the front-most space of
/// the jet's runway with no jet parked in the way, or its own space. A jet
/// that can give up its space (missing, airborne, or busy on other
/// business) is no obstacle, but an idle or taxiing one stops the search; a
/// jet promoted forward swaps spaces with the one in front, if any, which
/// takes its old space.
pub fn calc_best_parking_assignment(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    id: crate::object::ObjectId,
) -> io::Result<Option<BestParkingAssignment>> {
    // The search may make a blocking jet give up a pending command.
    let mut spaces = deck(list, object, module).spaces.clone();
    let Some(my_index) = spaces.iter().position(|s| s.object_in_space == id) else {
        return Ok(None);
    };
    let runway = spaces[my_index].runway;
    let mut pos = spaces[my_index].prep;
    let mut best: Option<(usize, crate::object::ObjectId)> = None;
    let mut check_for_plane_in_way = false;
    for index in 0..spaces.len() {
        let non_idle = list.find(spaces[index].object_in_space);
        if index == my_index {
            if let Some((best_index, best_id)) = best {
                spaces[my_index].object_in_space = best_id;
                spaces[best_index].object_in_space = id;
                deck(list, object, module).spaces = spaces;
                return Ok(Some(BestParkingAssignment {
                    promoted: true,
                    pos,
                }));
            }
            return Ok(Some(BestParkingAssignment {
                promoted: false,
                pos,
            }));
        }
        if spaces[index].runway != runway {
            continue;
        }
        if non_idle.is_none() || is_able_to_give_up_parking_space(list, object, module, non_idle)? {
            if !check_for_plane_in_way {
                best = Some((index, spaces[index].object_in_space));
                check_for_plane_in_way = true;
                pos = spaces[index].prep;
            }
        } else if check_for_plane_in_way {
            // A plane parked between it and the best spot.
            check_for_plane_in_way = false;
            pos = spaces[my_index].prep;
            best = None;
        }
    }
    Ok(Some(BestParkingAssignment {
        promoted: false,
        pos,
    }))
}

/// `FlightDeckBehavior::exitObjectViaDoor`: a replacement takes the first
/// empty space and appears at its runway's first creation point, facing as
/// it does, in the pathfinder's map, and taxis from the hangar to the space.
pub(crate) fn exit_object_via_door(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
) -> io::Result<()> {
    let id = list.objects[made].id;
    let d = deck(list, object, module);
    let Some(at) = d
        .spaces
        .iter()
        .position(|s| s.object_in_space == INVALID_ID)
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a flight deck made a jet with no space for it",
        ));
    };
    d.spaces[at].object_in_space = id;
    let (prep, runway) = (d.spaces[at].prep, d.spaces[at].runway);
    let offset = crate::ai::jet::parking_offset(list, ctx, made);
    if reserve_space(list, ctx, object, module, id, offset)?.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a flight deck made a jet with no space for it",
        ));
    }
    let d = deck(list, object, module);
    let start = d.runways[runway].creation.first().copied();
    let angle = d.runways[runway].start_orient;
    let Some(start) = start else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a flight deck's runway has no creation points",
        ));
    };
    set_position(list, ctx, made, start)?;
    set_orientation(list, ctx, made, angle)?;
    crate::pathfind::add_object_to_pathfind_map(list, ctx, made);
    if let Some(ai) = ai_module(list, made) {
        let carrier = list.objects[object].id;
        crate::ai::moving::ai_follow_path(
            list,
            ctx,
            made,
            ai,
            vec![prep],
            carrier,
            crate::module::CommandSource::Ai,
            true,
        )?;
    }
    Ok(())
}

/// `queueCreateUnit` of a replacement, which the player pays for: refused by
/// `BuildAssistant::canMakeUnit` for lack of a button, room, parking space or
/// money. The original asks for the id as the argument, so it is taken even
/// when refused; the deck has no order to bind, so the result is ignored.
fn queue_replacement(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    thing: usize,
) {
    let id = crate::production::request_unique_unit_id(list, ctx, object);
    crate::production::queue_create_unit(list, ctx, object, thing, id);
}

/// `FlightDeckBehavior::releaseSpace`, with `purgeDead`: the dead lose their
/// spaces too, and the one released no longer stands at the deck's height.
pub(crate) fn release_space(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    id: crate::object::ObjectId,
) {
    let spaces = std::mem::take(&mut deck(list, object, module).spaces);
    let spaces = spaces
        .into_iter()
        .map(|mut space| {
            if space.object_in_space == id || live(list, space.object_in_space).is_none() {
                space.object_in_space = INVALID_ID;
            }
            space
        })
        .collect();
    deck(list, object, module).spaces = spaces;
    if let Some(jet) = list.find(id) {
        list.objects[jet].status &= !crate::death::status_bit("DECK_HEIGHT_OFFSET");
    }
}

/// `RunwayReservationType`: which of a runway's two reservations to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunwayReservationType {
    /// `RESERVATION_TAKEOFF`.
    Takeoff,
    /// `RESERVATION_LANDING`.
    Landing,
}

/// `FlightDeckBehavior::getRunwayReservation`: the jet holding the runway
/// for takeoff or landing. Its info is built first and the dead purged, so
/// a reservation left by a dead jet reads as none.
pub fn runway_reservation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    runway: usize,
    reservation_type: RunwayReservationType,
) -> io::Result<crate::object::ObjectId> {
    let data = module_data_of(list, ctx, object, module);
    build_info(list, ctx, object, module, data)?;
    purge_dead(list, object, module);
    let runway = &deck(list, object, module).runways[runway];
    Ok(match reservation_type {
        RunwayReservationType::Takeoff => runway.in_use_by_for_takeoff,
        RunwayReservationType::Landing => runway.in_use_by_for_landing,
    })
}

/// `FlightDeckBehavior::transferRunwayReservationToNextInLineForTakeoff`:
/// a carrier controls takeoff itself, so it has no next in line to hand the
/// runway to.
pub fn transfer_runway_reservation_to_next_in_line_for_takeoff(
    _list: &mut ObjectList,
    _ctx: &mut NewObjectContext<'_>,
    _object: usize,
    _module: usize,
    _id: crate::object::ObjectId,
) -> io::Result<()> {
    Ok(())
}

/// `FlightDeckBehavior::reserveRunway`: a jet with a space may reserve its
/// runway; one already its own for the same purpose is no change. Takeoff
/// looks only at the front row of spaces, the first `NumRunways`, since a
/// jet cannot take off from the back; landing looks at every space. A
/// runway another jet already holds for the same purpose refuses.
pub fn reserve_runway(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: crate::object::ObjectId,
    for_landing: bool,
) -> io::Result<bool> {
    let data = module_data_of(list, ctx, object, module);
    build_info(list, ctx, object, module, data)?;
    purge_dead(list, object, module);
    let d = deck(list, object, module);
    let spaces = if for_landing {
        d.spaces.as_slice()
    } else {
        &d.spaces[..d.spaces.len().min(data.num_cols.max(0) as usize)]
    };
    let Some(runway) = spaces
        .iter()
        .find(|space| space.object_in_space == id)
        .map(|space| space.runway)
    else {
        return Ok(false);
    };
    let info = &mut deck(list, object, module).runways[runway];
    let in_use = if for_landing {
        &mut info.in_use_by_for_landing
    } else {
        &mut info.in_use_by_for_takeoff
    };
    if *in_use == id {
        return Ok(true);
    }
    if *in_use == INVALID_ID {
        *in_use = id;
        return Ok(true);
    }
    Ok(false)
}

/// `FlightDeckBehavior::releaseRunway`: every runway the jet held, for
/// takeoff or landing, goes free. The deck's info is built and the dead
/// purged first, as every reservation query does.
pub fn release_runway(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: crate::object::ObjectId,
) -> io::Result<()> {
    let data = module_data_of(list, ctx, object, module);
    build_info(list, ctx, object, module, data)?;
    purge_dead(list, object, module);
    for runway in &mut deck(list, object, module).runways {
        if runway.in_use_by_for_takeoff == id {
            runway.in_use_by_for_takeoff = INVALID_ID;
        }
        if runway.in_use_by_for_landing == id {
            runway.in_use_by_for_landing = INVALID_ID;
        }
    }
    Ok(())
}

/// `FlightDeckBehavior::isAbleToGiveUpParkingSpace`: a missing or
/// airborne jet can; an idle one cannot, nor one taxiing to its space. A
/// busy jet whose pending command is to enter, or on a deck ordered to
/// idle, has that command purged and cannot; one reserved for takeoff
/// cannot; any other busy jet can.
pub fn is_able_to_give_up_parking_space(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    jet: Option<usize>,
) -> io::Result<bool> {
    let Some(jet) = jet else {
        return Ok(true);
    };
    if list.objects[jet].status & OBJECT_STATUS_AIRBORNE_TARGET != 0 {
        return Ok(true);
    }
    let Some(jet_module) = ai_module(list, jet) else {
        return Ok(false);
    };
    if crate::ai::is_idle_now(list, jet, jet_module)
        || crate::ai::jet::is_taxiing_to_parking(list, jet, jet_module)
    {
        return Ok(false);
    }
    let id = list.objects[jet].id;
    let (pending_enter, designated_idle, reserved) = {
        let deck = ai(list, object, module)
            .flight_deck
            .as_ref()
            .expect("a flight deck's state");
        let pending_enter = ai(list, jet, jet_module)
            .jet
            .as_ref()
            .and_then(|jet| jet.pending_command())
            .is_some_and(|command| matches!(command, AiCommand::Enter(_)));
        let designated_idle = deck.designated_command.as_ref() == Some(&AiCommand::Idle);
        (
            pending_enter,
            designated_idle,
            deck.runways
                .iter()
                .any(|runway| runway.in_use_by_for_takeoff == id),
        )
    };
    if pending_enter || designated_idle {
        if let Some(jet) = ai_mut(list, jet, jet_module).jet.as_mut() {
            jet.purge_pending_command();
        }
        return Ok(false);
    }
    Ok(!reserved)
}

/// `FlightDeckBehavior::isAbleToMoveForward`: an idle or reloading jet on
/// the deck.
fn is_able_to_move_forward(list: &ObjectList, jet: usize) -> io::Result<bool> {
    let Some(m) = ai_module(list, jet) else {
        return Ok(false);
    };
    if list.objects[jet].status & OBJECT_STATUS_AIRBORNE_TARGET != 0 {
        return Ok(false);
    }
    Ok(crate::ai::is_idle_now(list, jet, m) || crate::ai::jet::is_reloading(list, jet, m))
}

/// `FlightDeckBehavior::hasReservedSpace`.
pub(crate) fn has_reserved_space(deck: &FlightDeck, id: crate::object::ObjectId) -> bool {
    deck.got_info && id != INVALID_ID && deck.spaces.iter().any(|s| s.object_in_space == id)
}

/// `FlightDeckBehavior::resetWakeFrame`.
fn reset_wake_frame(deck: &mut FlightDeck, now: u32) {
    deck.next_heal_frame = if deck.healing.is_empty() {
        crate::update::UPDATE_SLEEP_FOREVER
    } else {
        now + HEAL_RATE_FRAMES
    };
}

/// `FlightDeckBehavior::setHealee`: added once, or removed, resetting the
/// next heal frame whenever the list changes.
pub(crate) fn set_healee(deck: &mut FlightDeck, id: crate::object::ObjectId, add: bool, now: u32) {
    if add {
        if !deck.healing.contains(&id) {
            deck.healing.push(id);
            reset_wake_frame(deck, now);
        }
    } else if deck.healing.contains(&id) {
        deck.healing.retain(|&h| h != id);
        reset_wake_frame(deck, now);
    }
}

/// `FlightDeckBehavior::killAllParkedUnits`: those with a space, but for
/// any above the terrain and not taking off or landing.
fn kill_all_parked_units(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    purge_dead(list, object, module);
    let parked: Vec<crate::object::ObjectId> = deck(list, object, module)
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
    purge_dead(list, object, module);
    Ok(())
}

/// `FlightDeckBehavior::onDie`: its spaces are up to date, and every jet
/// on the deck dies but for one above the terrain and not taking off or
/// landing.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FlightDeckBehaviorModuleData,
) -> io::Result<()> {
    build_info(list, ctx, object, module, data)?;
    kill_all_parked_units(list, ctx, object, module)
}

/// `FlightDeckBehavior::update`, every frame: the spaces are built
/// ([`build_info`]), their dead jets purged along with any runway
/// reservation left by a dead jet (`purgeDead`), and those due a heal
/// healed. Each cleanup period, a space whose
/// jet is gone or can give it up takes the first jet of its runway
/// behind it that can move forward (`isAbleToMoveForward`), swapping
/// their assignments and taxiing it forward; one jet moves up per runway
/// per cleanup, which then waits the human follow period. A busy jet with
/// a pending entry command (or a deck ordered to idle) has it purged by
/// the parking rule, and a jet reserved for takeoff keeps its space. A
/// carrier with an empty space and a production queue, not producing and
/// past its delay, queues a replacement. With no jet it may not attack.
/// Then each runway's launch wave: with takeoff orders, its parked front
/// jet raises the ramp and, once it is up, gets the deck's order.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FlightDeckBehaviorModuleData,
) -> io::Result<u32> {
    build_info(list, ctx, object, module, data)?;
    purge_dead(list, object, module);
    let mut spaces = deck(list, object, module).spaces.clone();
    let now = ctx.frame;
    let healing = deck(list, object, module).healing.clone();
    let alive: Vec<_> = healing
        .iter()
        .copied()
        .filter(|&id| live(list, id).is_some())
        .collect();
    if alive.len() != healing.len() {
        deck(list, object, module).healing = alive;
        reset_wake_frame(deck(list, object, module), now);
    }
    if now >= deck(list, object, module).next_heal_frame {
        deck(list, object, module).next_heal_frame = now + HEAL_RATE_FRAMES;
        // `HEAL_RATE_FRAMES * healAmount * SECONDS_PER_LOGICFRAME_REAL` in
        // the source; retail multiplies the frame time by the amount first,
        // then by the rate (0x6745f6-0x674628).
        let amount = (1.0 / 30.0) * data.heal_amount * HEAL_RATE_FRAMES as f32;
        for id in deck(list, object, module).healing.clone() {
            if let Some(jet) = live(list, id) {
                crate::body::attempt_healing(list, ctx, jet, amount, Some(object))?;
            }
        }
    }
    if now >= deck(list, object, module).next_cleanup_frame {
        deck(list, object, module).next_cleanup_frame = now + data.cleanup_frames;
        let cols = data.num_cols.max(0) as usize;
        // One promotion per runway per cleanup: after a jet moves up, its
        // runway is skipped until the next cleanup, which a promotion lags
        // by the human follow period.
        let mut complete = vec![false; cols];
        for i in 0..spaces.len() {
            let jet = live(list, spaces[i].object_in_space);
            if !is_able_to_give_up_parking_space(list, object, module, jet)? {
                continue;
            }
            let runway = spaces[i].runway;
            // The spaces are row-major, so the first space behind this one
            // on its runway is one row down.
            let mut behind = i + cols;
            while behind < spaces.len() && complete[runway] {
                behind += 1;
            }
            if behind >= spaces.len() {
                continue;
            }
            let Some(parked) = live(list, spaces[behind].object_in_space) else {
                continue;
            };
            if !is_able_to_move_forward(list, parked)? {
                continue;
            }
            // Swap their assignments: the parked jet takes the front space,
            // and the jet that gave it up (if any) takes the rear one.
            let parked_id = list.objects[parked].id;
            let front_id = jet.map_or(INVALID_ID, |j| list.objects[j].id);
            spaces[i].object_in_space = parked_id;
            spaces[behind].object_in_space = front_id;
            let prep = spaces[i].prep;
            {
                let d = deck(list, object, module);
                d.spaces[i].object_in_space = parked_id;
                d.spaces[behind].object_in_space = front_id;
            }
            list.objects[parked].status |= crate::death::status_bit("REASSIGN_PARKING");
            let carrier = list.objects[object].id;
            if let Some(m) = ai_module(list, parked) {
                crate::ai::moving::ai_follow_path(
                    list,
                    ctx,
                    parked,
                    m,
                    vec![prep],
                    carrier,
                    crate::module::CommandSource::Ai,
                    true,
                )?;
            }
            complete[runway] = true;
            deck(list, object, module).next_cleanup_frame = now + data.human_follow_frames;
        }
        // `aiFollowExitProductionPath` may have reserved the front space
        // again, so the deck's own spaces are the current ones.
        spaces = deck(list, object, module).spaces.clone();
    }
    if deck(list, object, module).next_allowed_production_frame <= now {
        deck(list, object, module).started_production_frame = crate::update::UPDATE_SLEEP_FOREVER;
    }
    if spaces.iter().any(|s| s.object_in_space == INVALID_ID) {
        let queue = crate::production::production(list, ctx, object).map(|p| p.queue.len());
        let d = deck(list, object, module);
        if queue == Some(0) && now >= d.next_allowed_production_frame && d.has_payload {
            let payload = ctx.things.find_index(&data.thing_template_name);
            queue_replacement(list, ctx, object, payload.expect("a flight deck's payload"));
            let d = deck(list, object, module);
            d.started_production_frame = now;
            d.next_allowed_production_frame =
                now + data.replacement_frames + data.dock_animation_frames;
        }
    }
    let has_aircraft = spaces.iter().any(|s| s.object_in_space != INVALID_ID);
    let o = &mut list.objects[object];
    if has_aircraft {
        o.status &= !OBJECT_STATUS_NO_ATTACK;
    } else {
        o.status |= OBJECT_STATUS_NO_ATTACK;
    }
    deck(list, object, module).spaces = spaces;
    // Is each runway's next wave due? A parked jet in its front space, in
    // position, on a deck with takeoff orders raises the ramp; once it is
    // up, the jet gets the order, and the next wave, the catapult's steam
    // and the ramp's lowering are timed from then.
    let cols = (data.num_cols.max(0) as usize).min(2);
    for i in 0..cols {
        let id = deck_ref(list, object, module)
            .spaces
            .get(i)
            .map_or(INVALID_ID, |s| s.object_in_space);
        let jet = if id == INVALID_ID {
            None
        } else {
            list.find(id)
        };
        if let Some(jet) = jet {
            if !is_able_to_give_up_parking_space(list, object, module, Some(jet))?
                && is_in_position_to_takeoff(list, object, module, cols, jet)
                && has_takeoff_orders(list, object, module)
                && deck_ref(list, object, module).next_launch_wave_frame[i] <= now
            {
                if !deck_ref(list, object, module).ramp_up[i] {
                    let d = deck(list, object, module);
                    d.ramp_up[i] = true;
                    d.ramp_up_frame[i] = now + data.launch_ramp_frames;
                    d.lower_ramp_frame[i] = crate::update::UPDATE_SLEEP_FOREVER;
                    set_ramp_condition(list, object, i, true);
                }
                let d = deck_ref(list, object, module);
                if d.ramp_up[i] && d.ramp_up_frame[i] <= now && ai_module(list, jet).is_some() {
                    propagate_order_to_specific_plane(list, ctx, object, module, jet)?;
                    let d = deck(list, object, module);
                    d.next_launch_wave_frame[i] = now + data.launch_wave_frames;
                    d.catapult_system_frame[i] = now + data.catapult_fire_frames;
                    d.lower_ramp_frame[i] = now + data.lower_ramp_frames;
                }
            }
        }
        // The catapult's steam is a particle system, for the client alone.
        let d = deck(list, object, module);
        if d.catapult_system_frame[i] <= now
            && !data.runway_info[i].catapult_particle_system.is_empty()
        {
            d.catapult_system_frame[i] = crate::update::UPDATE_SLEEP_FOREVER;
        }
        let d = deck(list, object, module);
        if d.ramp_up[i] && d.lower_ramp_frame[i] <= now {
            d.ramp_up[i] = false;
            set_ramp_condition(list, object, i, false);
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `FlightDeckBehavior::aiDoCommand`: only a command from outside the AI
/// changes the deck's designated order, and the base class AI is never
/// extended. A guard position, an attack position, an object attack (forced
/// or not), an attack move and idle are recorded with their target and
/// position and passed to every jet that can give up its space; anything
/// else resets the command alone, leaving the target and position.
pub(crate) fn ai_do_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    source: crate::module::CommandSource,
) -> io::Result<()> {
    if source == crate::module::CommandSource::Ai {
        return Ok(());
    }
    let recorded = match &command {
        AiCommand::Guard(crate::module::GuardTarget::Position(p), _)
        | AiCommand::AttackPosition { pos: p, .. }
        | AiCommand::AttackMove(p) => Some((INVALID_ID, *p)),
        AiCommand::AttackObject { victim, .. } => Some((*victim, [0.0; 3])),
        AiCommand::Idle => Some((INVALID_ID, [0.0; 3])),
        _ => None,
    };
    let d = deck(list, object, module);
    match recorded {
        Some((target, position)) => {
            d.designated_target = target;
            d.designated_position = position;
            d.designated_command = Some(command);
            propagate_orders_to_planes(list, ctx, object, module)
        }
        None => {
            d.designated_command = None;
            Ok(())
        }
    }
}

/// The ramp of runway `i` opening (`DOOR_2_OPENING` for the first
/// runway, `DOOR_3_OPENING` for the second) or closing.
fn set_ramp_condition(list: &mut ObjectList, object: usize, i: usize, opening: bool) {
    const OPENING: [&str; 2] = ["DOOR_2_OPENING", "DOOR_3_OPENING"];
    const CLOSING: [&str; 2] = ["DOOR_2_CLOSING", "DOOR_3_CLOSING"];
    let (clear, set) = if opening {
        (CLOSING[i], OPENING[i])
    } else {
        (OPENING[i], CLOSING[i])
    };
    let conditions = &mut list.objects[object].module_conditions;
    *conditions =
        (*conditions & !crate::art::condition_bit(clear)) | crate::art::condition_bit(set);
}

/// `FlightDeckBehavior::propagateOrdersToPlanes`: every jet in a space
/// that can give it up (one already out) gets the designated order.
fn propagate_orders_to_planes(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let count = deck_ref(list, object, module).spaces.len();
    for i in 0..count {
        let Some(space) = deck_ref(list, object, module).spaces.get(i) else {
            break;
        };
        let id = space.object_in_space;
        if id == INVALID_ID {
            continue;
        }
        let Some(jet) = list.find(id) else {
            continue;
        };
        if is_able_to_give_up_parking_space(list, object, module, Some(jet))? {
            propagate_order_to_specific_plane(list, ctx, object, module, jet)?;
        }
    }
    Ok(())
}

/// `FlightDeckBehavior::hasTakeoffOrders`: a guard, a position attack or
/// an attack move always; an object attack while its target exists (else
/// the order is dropped); idle or none never.
fn has_takeoff_orders(list: &mut ObjectList, object: usize, module: usize) -> bool {
    let target = deck_ref(list, object, module).designated_target;
    let target_exists = target != INVALID_ID && list.find(target).is_some();
    let d = deck(list, object, module);
    match d.designated_command {
        Some(
            AiCommand::Guard(crate::module::GuardTarget::Position(_), _)
            | AiCommand::AttackPosition { .. }
            | AiCommand::AttackMove(_),
        ) => true,
        Some(AiCommand::AttackObject { .. }) => {
            if target_exists {
                return true;
            }
            d.designated_command = None;
            d.designated_target = INVALID_ID;
            false
        }
        _ => false,
    }
}

/// `FlightDeckBehavior::propagateOrderToSpecificPlane`: the jet guards or
/// attacks the designated position, force-attacks the designated object
/// (as a player's order), attack-moves, or for idle enters the carrier.
fn propagate_order_to_specific_plane(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    jet: usize,
) -> io::Result<()> {
    let Some(jet_module) = ai_module(list, jet) else {
        return Ok(());
    };
    let (command, target, position) = {
        let d = deck_ref(list, object, module);
        (
            d.designated_command.clone(),
            d.designated_target,
            d.designated_position,
        )
    };
    use crate::module::CommandSource;
    let unlimited = crate::weapon::NO_MAX_SHOTS_LIMIT;
    match command {
        Some(AiCommand::Guard(crate::module::GuardTarget::Position(_), _)) => {
            crate::ai::guard::ai_guard(
                list,
                ctx,
                jet,
                jet_module,
                crate::module::GuardTarget::Position(position),
                crate::module::GuardMode::Normal,
                CommandSource::Ai,
            )
        }
        Some(AiCommand::AttackPosition { .. }) => crate::ai::chase::ai_attack_position(
            list,
            ctx,
            jet,
            jet_module,
            position,
            unlimited,
            CommandSource::Ai,
        ),
        Some(AiCommand::AttackObject { .. }) => match list.find(target) {
            Some(victim) => crate::ai::attack::ai_force_attack_object_with_max_shots(
                list,
                ctx,
                jet,
                jet_module,
                victim,
                unlimited,
                CommandSource::Player,
            ),
            None => Ok(()),
        },
        Some(AiCommand::AttackMove(_)) => crate::ai::moving::ai_attack_move_to_position(
            list,
            ctx,
            jet,
            jet_module,
            position,
            CommandSource::Ai,
        ),
        Some(AiCommand::Idle) => {
            crate::ai::moving::ai_enter(list, ctx, jet, jet_module, object, CommandSource::Ai)
        }
        _ => Ok(()),
    }
}

/// `FlightDeckBehavior::isInPositionToTakeoff`: a jet with an AI in a
/// front space, within `sqrt(10)` of its prep point, centres measured in
/// 2D.
fn is_in_position_to_takeoff(
    list: &ObjectList,
    object: usize,
    module: usize,
    cols: usize,
    jet: usize,
) -> bool {
    if ai_module(list, jet).is_none() {
        return false;
    }
    let id = list.objects[jet].id;
    let d = deck_ref(list, object, module);
    for space in d.spaces.iter().take(cols) {
        if space.object_in_space == id {
            let p = list.objects[jet].position;
            let (dx, dy) = (space.prep[0] - p[0], space.prep[1] - p[1]);
            return dx * dx + dy * dy < 10.0;
        }
    }
    false
}
