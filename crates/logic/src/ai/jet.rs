//! `JetAIUpdate` (JetAIUpdate.cpp): a jet's own update, its parking place
//! and its return to base. The states of landing at and taking off from
//! an airfield are not ported.

use super::moving::{
    ending_move, exit_move_to_idle, internal_move_status, internal_on_enter, new_move_to,
    MoveStatus,
};
use super::{ai, ai_mut, unsupported, update};
use crate::contain::relationship;
use crate::flight_deck;
use crate::game_logic::is_kind_of;
use crate::module::{AiStateId, CommandSource, LOCOMOTORSET_NORMAL};
use crate::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::player::Relationship;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::module_data;
use iron_dunes_data::module::{JetAiUpdateModuleData, ModuleData};
use std::io;

const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// A `ParkingPlaceBehaviorInterface`: the airfield's index and its module.
#[derive(Clone, Copy)]
enum ParkingPlace {
    FlightDeck(usize, usize),
    /// Nothing reserves its spaces (a factory's exit is not ported), so it
    /// holds and heals no jet.
    Airfield,
}

/// `getPP`: a live airfield's first parking place behavior.
fn get_pp(list: &ObjectList, ctx: &NewObjectContext<'_>, id: ObjectId) -> Option<ParkingPlace> {
    let airfield = list.find(id)?;
    let a = &list.objects[airfield];
    let thing = &ctx.things.templates[a.template];
    if a.effectively_dead || !is_kind_of(thing, "FS_AIRFIELD") || a.status & OBJECT_STATUS_SOLD != 0
    {
        return None;
    }
    (0..a.modules.len()).find_map(|m| match module_data(list, ctx, airfield, m) {
        Some(ModuleData::FlightDeckBehavior(_)) => Some(ParkingPlace::FlightDeck(airfield, m)),
        Some(ModuleData::ParkingPlaceBehavior(_)) => Some(ParkingPlace::Airfield),
        _ => None,
    })
}

fn has_reserved_space(list: &ObjectList, pp: Option<ParkingPlace>, id: ObjectId) -> bool {
    match pp {
        Some(ParkingPlace::FlightDeck(airfield, m)) => {
            let deck = ai(list, airfield, m).flight_deck.as_ref();
            flight_deck::has_reserved_space(deck.expect("a flight deck's state"), id)
        }
        _ => false,
    }
}

/// `ParkingPlaceBehaviorInterface::setHealee`.
fn set_healee(list: &mut ObjectList, pp: Option<ParkingPlace>, id: ObjectId, add: bool, now: u32) {
    if let Some(ParkingPlace::FlightDeck(airfield, m)) = pp {
        let deck = ai_mut(list, airfield, m).flight_deck.as_mut();
        flight_deck::set_healee(deck.expect("a flight deck's state"), id, add, now);
    }
}

/// `JetAIUpdate::update`, every frame. The first time
/// (`getProducerLocation`), the producer's location is kept (its own
/// without one), and with no parking place reserved (a jet placed on the
/// map, or spawned by a script) it may fly, on its normal locomotors, or
/// else it taxis. Idle, it heals at its parking place while it may not
/// fly; a helicopter healed would take off, which is not ported. Allowed
/// to fly, it starts a return to base timer, if it has an idle time, and
/// on it returns for landing. Busy, it heals no more and its timer stops.
/// Its weapons start with full clips, so none is out of the ammo it must
/// return to reload. The AI update runs last, its sleep ignored. The
/// engines' ambient sound, the minimum height drawn, the exhaust and
/// lockon drawables are client effects.
pub(crate) fn update_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &JetAiUpdateModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    get_producer_location(list, ctx, object, module, data);
    let id = list.objects[object].id;
    let pp = get_pp(list, ctx, list.objects[object].producer);
    let allow_air = jet_state(list, object, module).allow_air_loco;
    if ai(list, object, module).is_idle() {
        if pp.is_some() {
            let o = &list.objects[object];
            if !allow_air
                && is_kind_of(&ctx.things.templates[o.template], "PRODUCED_AT_HELIPAD")
                && crate::body::health(o) == crate::body::max_health(o)
            {
                return Err(unsupported("a healed helicopter's takeoff is not ported"));
            }
            set_healee(list, pp, id, !allow_air, now);
        }
        let return_frame = jet_state(list, object, module).return_to_base_frame;
        if return_frame != 0 && now >= return_frame && allow_air {
            jet_state_mut(list, object, module).return_to_base_frame = 0;
            ai_mut(list, object, module).last_command_source = CommandSource::Ai;
            return_for_landing(list, ctx, object, module)?;
        } else if return_frame == 0 && data.return_to_base_idle_time > 0 && allow_air {
            jet_state_mut(list, object, module).return_to_base_frame =
                now.wrapping_add(data.return_to_base_idle_time);
        }
    } else {
        set_healee(list, pp, id, false, now);
        jet_state_mut(list, object, module).return_to_base_frame = 0;
    }
    update(list, ctx, object, module)?;
    Ok(UPDATE_SLEEP_NONE)
}

fn jet_state(list: &ObjectList, object: usize, module: usize) -> &crate::module::Jet {
    ai(list, object, module)
        .jet
        .as_ref()
        .expect("a jet's state")
}

fn jet_state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut crate::module::Jet {
    ai_mut(list, object, module)
        .jet
        .as_mut()
        .expect("a jet's state")
}

/// `JetAIUpdate::getProducerLocation`: see [`update_jet`].
fn get_producer_location(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &JetAiUpdateModuleData,
) {
    if jet_state(list, object, module).has_producer_location {
        return;
    }
    let o = &list.objects[object];
    let id = o.id;
    let location = list
        .find(o.producer)
        .map_or(o.position, |a| list.objects[a].position);
    let [x, y, _] = o.position;
    let pp = get_pp(list, ctx, o.producer);
    let allow_air = !has_reserved_space(list, pp, id);
    let surfaces = list.pathfinder.valid_surfaces_at(x, y);
    let now = ctx.frame;
    let state = ai_mut(list, object, module);
    let jet = state.jet.as_mut().expect("a jet's state");
    jet.producer_location = location;
    jet.allow_air_loco = allow_air;
    jet.has_producer_location = true;
    // On the ground it stays taxiing, as JetAIUpdate::chooseLocomotorSet
    // insists.
    state.choose_locomotor_set(
        &data.ai,
        LOCOMOTORSET_NORMAL,
        ctx.locomotors,
        now,
        ctx.random,
        surfaces,
    );
}

/// `findSuitableAirfield`, for whether there is one: reserving a space at
/// it is not ported, so finding one stops the map.
fn is_suitable_airfield_around(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    (0..list.objects.len()).any(|other| {
        if !list.is_live(other) {
            return false;
        }
        let a = &list.objects[other];
        is_kind_of(&ctx.things.templates[a.template], "FS_AIRFIELD")
            && a.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) == 0
            && !a.effectively_dead
            && relationship(list, ctx, object, other) == Relationship::Allies
            && get_pp(list, ctx, a.id).is_some()
    })
}

/// `setState(RETURNING_FOR_LANDING)`, `JetOrHeliReturnForLandingState::onEnter`:
/// a dead producer is forgotten and a suitable airfield sought; landing at
/// one is not ported. With none it fails, for `RETURN_TO_DEAD_AIRFIELD`.
fn return_for_landing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if get_pp(list, ctx, list.objects[object].producer).is_some()
        || is_suitable_airfield_around(list, ctx, object)
    {
        return Err(unsupported("a jet's landing at an airfield is not ported"));
    }
    list.objects[object].producer = INVALID_ID;
    enter_return_to_dead_airfield(list, ctx, object, module)
}

/// `JetOrHeliReturningToDeadAirfieldState::onEnter`: a move to where the
/// producer was, or where the jet first stood.
fn enter_return_to_dead_airfield(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let goal = jet_state(list, object, module).producer_location;
    let machine = ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine");
    machine.sleep_till = 0;
    let mut state = new_move_to(list, object, module, goal, true);
    internal_on_enter(list, ctx, object, module, &mut state)?;
    ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine")
        .state = AiStateId::ReturnToDeadAirfield(state);
    Ok(())
}

/// `AIInternalMoveToState::update` in `RETURN_TO_DEAD_AIRFIELD`: failing,
/// it enters itself again. Arrived, `CIRCLING_DEAD_AIRFIELD` would be
/// next, but its producer forgotten and its ammo not out, that fails on
/// entering, and the jet goes back to idle.
pub(super) fn update_return_to_dead_airfield(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    match internal_move_status(list, ctx, object, module)? {
        MoveStatus::Continue => {}
        MoveStatus::Arrived => exit_move_to_idle(list, ctx, object, module),
        MoveStatus::Failed => {
            ending_move(ai_mut(list, object, module));
            enter_return_to_dead_airfield(list, ctx, object, module)?;
        }
    }
    Ok(())
}
