//! `JetAIUpdate` (JetAIUpdate.cpp): a jet's or helicopter's own update and
//! commands, its machine of returning to an airfield, landing, taxiing,
//! reloading and taking off. A flight deck's parking and its takeoff and
//! landing runways are ported; guarding, docking and the jet's lockon are
//! not, nor are its attackers made to miss.

use super::locomotion::{scrub_velocity_2d, std_angle_diff};
use super::mood::current_weapons;
use super::moving::{
    ai_enter, ai_follow_path, ai_follow_waypoint_path, ai_move_away_from_unit, ai_move_to_object,
    ai_move_to_position_even_if_sleeping, ending_move, enter_idle, exit_follow_path,
    exit_out_of_the_way, exit_state_to_clear, follow_path_on_enter, follow_path_status,
    internal_move_status, internal_on_enter, new_move_to, out_of_the_way_on_enter, MoveStatus,
};
use super::{ai, ai_attack_move_to_position, ai_mut, attack, unsupported, update};
use crate::contain::relationship;
use crate::death::status_bit;
use crate::flight_deck;
use crate::game_logic::is_kind_of;
use crate::locomotor::{ALLOW_INVALID_POSITION, BIGNUM, PRECISE_Z_POS, ULTRA_ACCURATE};
use crate::module::{
    AiCommand, AiStateId, CommandSource, HeliFlightState, JetFlightState, LocomotorGoalType,
    ModuleState, PauseBeforeTakeoffState, TaxiMode, TaxiState, LOCOMOTORSET_NORMAL,
    LOCOMOTORSET_TAXIING,
};
use crate::object::{
    set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::parking_place::{self, PpInfo};
use crate::partition::{closest_object_to_position, HUGE_DIST};
use crate::pathfind::destination::adjust_destination;
use crate::pathfind::path::{Path, MAX_CPOP};
use crate::pathfind::{ai_module, update_goal};
use crate::physics::{physics_module, relative_angle_2d, unit_direction_2d};
use crate::player::Relationship;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::module_data;
use crate::weapon::{compute_bonus, WeaponStatus, BONUS_RATE_OF_FIRE};
use iron_dunes_data::module::{JetAiUpdateModuleData, ModuleData};
use iron_dunes_data::weapon::WEAPON_RELOAD_NAMES;
use std::f32::consts::PI;
use std::io;

const OBJECT_STATUS_SOLD: u128 = 1 << 19;
const OBJECT_STATUS_AIRBORNE_TARGET: u128 = super::OBJECT_STATUS_AIRBORNE_TARGET;
/// `HOW_OFTEN_TO_CHECK`, a second.
const HOW_OFTEN_TO_CHECK: i32 = 30;

/// A `ParkingPlaceBehaviorInterface`: the airfield's index and its module.
#[derive(Clone, Copy, PartialEq)]
enum ParkingPlace {
    FlightDeck(usize, usize),
    Airfield(usize, usize),
}

/// The states of `JetAIStateMachine` and `HeliAIStateMachine`, and idle.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Next {
    Idle,
    ReturningForLanding,
    AwaitClearance { landing: bool },
    TaxiToTakeoff,
    PauseBeforeTakeoff,
    TakingOff,
    Landing,
    TaxiFromLanding,
    TaxiFromHangar,
    ParkOrient,
    ReloadAmmo,
    ReturnToDeadAirfield,
    CirclingDeadAirfield,
}

/// `StateReturnType`.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    Continue,
    Success,
    Failure,
}

/// The machines' `defineState`s: where success and failure go.
fn transitions(state: Next, needs_runway: bool) -> (Next, Next) {
    use Next::*;
    if needs_runway {
        match state {
            ReturningForLanding => (AwaitClearance { landing: true }, ReturnToDeadAirfield),
            AwaitClearance { landing: false } => (TaxiToTakeoff, Idle),
            TaxiToTakeoff => (PauseBeforeTakeoff, Idle),
            PauseBeforeTakeoff => (TakingOff, Idle),
            AwaitClearance { landing: true } => (Landing, Idle),
            Landing => (TaxiFromLanding, Idle),
            TaxiFromLanding | TaxiFromHangar => (ParkOrient, Idle),
            ParkOrient => (ReloadAmmo, Idle),
            ReturnToDeadAirfield => (CirclingDeadAirfield, ReturnToDeadAirfield),
            TakingOff | ReloadAmmo | CirclingDeadAirfield | Idle => (Idle, Idle),
        }
    } else {
        match state {
            ReturningForLanding => (AwaitClearance { landing: true }, ReturnToDeadAirfield),
            AwaitClearance { landing: false } => (TakingOff, Idle),
            AwaitClearance { landing: true } => (ParkOrient, Idle),
            ParkOrient => (Landing, Idle),
            Landing => (ReloadAmmo, Idle),
            ReturnToDeadAirfield => (CirclingDeadAirfield, ReturnToDeadAirfield),
            _ => (Idle, Idle),
        }
    }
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
        Some(ModuleData::ParkingPlaceBehavior(_)) => Some(ParkingPlace::Airfield(airfield, m)),
        _ => None,
    })
}

fn has_reserved_space(list: &ObjectList, pp: Option<ParkingPlace>, id: ObjectId) -> bool {
    match pp {
        Some(ParkingPlace::FlightDeck(airfield, m)) => {
            let deck = ai(list, airfield, m).flight_deck.as_ref();
            flight_deck::has_reserved_space(deck.expect("a flight deck's state"), id)
        }
        Some(ParkingPlace::Airfield(airfield, m)) => {
            parking_place::has_reserved_space(list, airfield, m, id)
        }
        None => false,
    }
}

/// `ParkingPlaceBehaviorInterface::setHealee`.
fn set_healee(list: &mut ObjectList, pp: Option<ParkingPlace>, id: ObjectId, add: bool, now: u32) {
    match pp {
        Some(ParkingPlace::FlightDeck(airfield, m)) => {
            let deck = ai_mut(list, airfield, m).flight_deck.as_mut();
            flight_deck::set_healee(deck.expect("a flight deck's state"), id, add, now);
        }
        Some(ParkingPlace::Airfield(airfield, m)) => {
            parking_place::set_healee(list, airfield, m, id, add, now);
        }
        None => {}
    }
}

/// `JetAIUpdate::isTaxiingToParking`: on its way from the hangar or landing
/// to the space, or anywhere from there to taking off.
pub(crate) fn is_taxiing_to_parking(list: &ObjectList, object: usize, module: usize) -> bool {
    match ai(list, object, module).machine.as_ref().map(|m| &m.state) {
        Some(AiStateId::JetFlight(state)) => !state.landing,
        Some(AiStateId::AwaitingRunway { landing }) => !landing,
        Some(
            AiStateId::Taxi(_)
            | AiStateId::ParkOrient
            | AiStateId::ReloadAmmo { .. }
            | AiStateId::PauseBeforeTakeoff(_),
        ) => true,
        _ => false,
    }
}

/// `friend_getParkingOffset` of a jet, else 0.
pub(crate) fn parking_offset(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> f32 {
    (0..list.objects[object].modules.len())
        .find_map(|m| match module_data(list, ctx, object, m) {
            Some(ModuleData::JetAiUpdate(d)) => Some(d.parking_offset),
            _ => None,
        })
        .unwrap_or(0.0)
}

/// `reserveSpace`.
fn reserve_space(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    pp: ParkingPlace,
    id: ObjectId,
    offset: f32,
) -> io::Result<Option<PpInfo>> {
    match pp {
        ParkingPlace::FlightDeck(deck, m) => {
            flight_deck::reserve_space(list, ctx, deck, m, id, offset)
        }
        ParkingPlace::Airfield(airfield, m) => {
            parking_place::reserve_space(list, ctx, airfield, m, id, offset)
        }
    }
}

/// `ParkingPlaceBehaviorInterface::getRunwayCount`.
fn runway_count(list: &ObjectList, pp: ParkingPlace) -> usize {
    match pp {
        ParkingPlace::FlightDeck(deck, module) => ai(list, deck, module)
            .flight_deck
            .as_ref()
            .expect("a flight deck's state")
            .runways
            .len(),
        ParkingPlace::Airfield(airfield, module) => {
            parking_place::runway_count(list, airfield, module)
        }
    }
}

/// `ParkingPlaceBehaviorInterface::getRunwayReservation`.
fn runway_reservation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    pp: ParkingPlace,
    runway: usize,
) -> io::Result<ObjectId> {
    match pp {
        ParkingPlace::FlightDeck(deck, module) => flight_deck::runway_reservation(
            list,
            ctx,
            deck,
            module,
            runway,
            flight_deck::RunwayReservationType::Takeoff,
        ),
        ParkingPlace::Airfield(airfield, module) => {
            parking_place::runway_reservation(list, ctx, airfield, module, runway)
        }
    }
}

/// `ParkingPlaceBehaviorInterface::reserveRunway`.
fn reserve_runway(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    pp: ParkingPlace,
    id: ObjectId,
    landing: bool,
) -> io::Result<bool> {
    match pp {
        ParkingPlace::FlightDeck(deck, module) => {
            flight_deck::reserve_runway(list, ctx, deck, module, id, landing)
        }
        ParkingPlace::Airfield(airfield, module) => {
            parking_place::reserve_runway(list, ctx, airfield, module, id, landing)
        }
    }
}

/// `ParkingPlaceBehaviorInterface::releaseRunway`.
fn release_runway(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    pp: ParkingPlace,
    id: ObjectId,
) -> io::Result<()> {
    match pp {
        ParkingPlace::FlightDeck(deck, module) => {
            flight_deck::release_runway(list, ctx, deck, module, id)
        }
        ParkingPlace::Airfield(airfield, module) => {
            parking_place::release_runway(list, ctx, airfield, module, id)
        }
    }
}

/// `ParkingPlaceBehaviorInterface::transferRunwayReservationToNextInLineForTakeoff`.
fn transfer_runway_reservation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    pp: ParkingPlace,
    id: ObjectId,
) -> io::Result<()> {
    match pp {
        ParkingPlace::FlightDeck(deck, module) => {
            flight_deck::transfer_runway_reservation_to_next_in_line_for_takeoff(
                list, ctx, deck, module, id,
            )
        }
        ParkingPlace::Airfield(airfield, module) => {
            parking_place::transfer_runway_reservation(list, ctx, airfield, module, id)
        }
    }
}

/// `ParkingPlaceBehaviorInterface::releaseSpace`, for a jet leaving a deck
/// as well as an airfield.
fn release_parking_space(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    pp: ParkingPlace,
    id: ObjectId,
) -> io::Result<()> {
    match pp {
        ParkingPlace::FlightDeck(deck, module) => {
            flight_deck::release_space(list, deck, module, id);
            Ok(())
        }
        ParkingPlace::Airfield(airfield, module) => {
            parking_place::release_space(list, ctx, airfield, module, id)
        }
    }
}

/// `ParkingPlaceBehaviorInterface::calcPPInfo` of either kind. A flight
/// deck builds and purges its info through `reserveSpace`, which is
/// idempotent for a jet that already holds a space.
fn pp_info(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    pp: ParkingPlace,
    id: ObjectId,
    offset: f32,
) -> io::Result<Option<PpInfo>> {
    match pp {
        ParkingPlace::FlightDeck(deck, module) => {
            flight_deck::reserve_space(list, ctx, deck, module, id, offset)
        }
        ParkingPlace::Airfield(airfield, module) => {
            Ok(parking_place::calc_pp_info(list, ctx, airfield, module, id))
        }
    }
}

/// The landing strip of a deck's space, when the jet has one.
fn deck_landing_points(
    list: &ObjectList,
    deck: usize,
    module: usize,
    id: ObjectId,
) -> Option<([f32; 3], [f32; 3])> {
    let deck = ai(list, deck, module).flight_deck.as_ref()?;
    let space = deck
        .spaces
        .iter()
        .find(|space| space.object_in_space == id)?;
    let runway = deck.runways.get(space.runway)?;
    Some((runway.landing_start, runway.landing_end))
}

fn jet_data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
) -> &'a JetAiUpdateModuleData {
    match module_data(list, ctx, object, module) {
        Some(ModuleData::JetAiUpdate(d)) => d,
        _ => unreachable!("a jet's data"),
    }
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

fn machine_state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut AiStateId {
    &mut ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine")
        .state
}

fn is_helipad_craft(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "PRODUCED_AT_HELIPAD",
    )
}

/// `friend_isTakeoffOrLandingInProgress`, of whatever jet it is.
pub(crate) fn is_takeoff_or_landing_in_progress(list: &ObjectList, object: usize) -> bool {
    list.objects[object].modules.iter().any(|m| match &m.state {
        ModuleState::Ai(state) => state
            .jet
            .as_ref()
            .is_some_and(|j| j.takeoff_in_progress || j.landing_in_progress),
        _ => false,
    })
}

/// `isOutOfSpecialReloadAmmo`: with at least one weapon to return to base
/// to reload, and every such weapon out of ammo.
pub(crate) fn is_out_of_special_reload_ammo(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    let templates = current_weapons(list, ctx, object);
    let now = ctx.frame;
    let (mut specials, mut out) = (0, 0);
    for (slot, template) in templates.iter().enumerate() {
        let Some(template) = template else {
            continue;
        };
        let Some(weapon) = list.objects[object].weapon_set.weapons[slot].as_mut() else {
            continue;
        };
        if WEAPON_RELOAD_NAMES[template.reload_type] != "RETURN_TO_BASE" {
            continue;
        }
        specials += 1;
        if weapon.get_status(now) == WeaponStatus::OutOfAmmo {
            out += 1;
        }
    }
    specials > 0 && out == specials
}

/// `chooseLocomotorSet`, whose choices [`crate::module::AiState`] makes.
fn choose_set(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    set: usize,
) {
    let [x, y, _] = list.objects[object].position;
    let surfaces = list
        .pathfinder
        .valid_surfaces_at(list.objects[object].layer, x, y);
    let now = ctx.frame;
    let data = jet_data(list, ctx, object, module);
    let changed = ai_mut(list, object, module).choose_locomotor_set_noting_change(
        &data.ai,
        set,
        ctx.locomotors,
        now,
        ctx.random,
        surfaces,
    );
    if changed == Some(true) {
        list.recompute_group_speed_of(object);
    }
}

/// The current locomotor's flags, with those set and cleared.
pub(crate) fn set_locomotor_flags(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    set: u32,
    clear: u32,
) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        let flags = &mut state.locomotor_set.locomotors[current].flags;
        *flags = (*flags | set) & !clear;
    }
}

pub(super) fn set_max_lift(list: &mut ObjectList, object: usize, module: usize, lift: f32) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].max_lift = lift;
    }
}

/// `setLocomotorGoalNone`: taking off or landing with its air locomotors
/// and not allowed to circle, it flies on ahead instead.
/// Every unit's `setLocomotorGoalNone` goes through this, as it is virtual;
/// any other unit just has no goal.
pub(crate) fn set_locomotor_goal_none(list: &mut ObjectList, object: usize, module: usize) {
    let onward = ai(list, object, module).jet.as_ref().is_some_and(|jet| {
        (jet.takeoff_in_progress || jet.landing_in_progress)
            && jet.allow_air_loco
            && !jet.allow_circling
    });
    let goal = if onward {
        let o = &list.objects[object];
        let dir = unit_direction_2d(o);
        let mut desired = o.position;
        desired[0] += dir[0] * 1000.0;
        desired[1] += dir[1] * 1000.0;
        LocomotorGoalType::PositionExplicit(desired)
    } else {
        LocomotorGoalType::None
    };
    ai_mut(list, object, module).locomotor_goal = goal;
}

/// `JetAIUpdate::update`, every frame. The first time, the producer's
/// location is kept ([`get_producer_location`]). Idle or reloading, it
/// heals at its parking place while it may not fly, unless a helicopter
/// is healed in full and takes off; out of ammo it returns to reload, a
/// pending command is done (once any reload ends), and an idle time runs
/// out and returns it to base. Busy, it heals no more and its timer
/// stops. Attacking keeps the attack locomotors from expiring, and the
/// AI update runs last, its sleep ignored. Moving on its air locomotor
/// shows `JETEXHAUST`. Interrupting a guard to reload is not ported, as
/// guarding is not. The engines' ambient sound, the minimum height drawn
/// and the lockon drawables are client effects.
pub(crate) fn update_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &JetAiUpdateModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    get_producer_location(list, ctx, object, module);
    choose_taxi_set_if_landed(list, ctx, object, module);
    let id = list.objects[object].id;
    let pp = get_pp(list, ctx, list.objects[object].producer);
    let state = ai(list, object, module);
    let reloading = matches!(
        state.machine.as_ref().map(|m| &m.state),
        Some(AiStateId::ReloadAmmo { .. })
    );
    if state.is_idle_base() || reloading {
        if pp.is_some() {
            let o = &list.objects[object];
            let jet = jet_state(list, object, module);
            if !jet.allow_air_loco
                && !jet.has_pending_command
                && is_helipad_craft(list, ctx, object)
                && crate::body::health(o) == crate::body::max_health(o)
            {
                set_healee(list, pp, id, false, now);
                jet_state_mut(list, object, module).allow_air_loco = true;
                exit_state_to_clear(list, ctx, object, module)?;
                ai_mut(list, object, module).last_command_source = CommandSource::Ai;
                set_state(
                    list,
                    ctx,
                    object,
                    module,
                    Next::AwaitClearance { landing: false },
                )?;
            } else {
                let add = !jet.allow_air_loco;
                set_healee(list, pp, id, add, now);
            }
        }
        let jet = jet_state(list, object, module);
        let (allow_air, pending, return_frame) = (
            jet.allow_air_loco,
            jet.has_pending_command,
            jet.return_to_base_frame,
        );
        if is_out_of_special_reload_ammo(list, ctx, object) && allow_air {
            let jet = jet_state_mut(list, object, module);
            jet.return_to_base_frame = 0;
            jet.use_special_return_loco = true;
            ai_mut(list, object, module).last_command_source = CommandSource::Ai;
            set_state(list, ctx, object, module, Next::ReturningForLanding)?;
        } else if pending && !is_reloading(list, object, module) {
            let jet = jet_state_mut(list, object, module);
            jet.return_to_base_frame = 0;
            jet.has_pending_command = false;
            do_recent_command(list, ctx, object, module)?;
        } else if return_frame != 0 && now >= return_frame && allow_air {
            let jet = jet_state_mut(list, object, module);
            jet.return_to_base_frame = 0;
            jet.use_special_return_loco = false;
            ai_mut(list, object, module).last_command_source = CommandSource::Ai;
            set_state(list, ctx, object, module, Next::ReturningForLanding)?;
        } else if return_frame == 0 && data.return_to_base_idle_time > 0 && allow_air {
            jet_state_mut(list, object, module).return_to_base_frame =
                now.wrapping_add(data.return_to_base_idle_time);
        }
    } else {
        set_healee(list, pp, id, false, now);
        jet_state_mut(list, object, module).return_to_base_frame = 0;
        // Out of ammo in a guard or hunt, it returns to reload at once and
        // resumes the command after.
        let jet = jet_state(list, object, module);
        let (interruptible, allow_air) = (jet.allow_interrupt_for_reload, jet.allow_air_loco);
        if interruptible && is_out_of_special_reload_ammo(list, ctx, object) && allow_air {
            let jet = jet_state_mut(list, object, module);
            jet.use_special_return_loco = true;
            jet.has_pending_command = true;
            jet.allow_interrupt_for_reload = false;
            ai_mut(list, object, module).last_command_source = CommandSource::Ai;
            set_state(list, ctx, object, module, Next::ReturningForLanding)?;
        }
    }
    // The exhaust shows while it moves on its air locomotor.
    let moving = match physics_module(list, ctx, object) {
        Some(p) => crate::physics::velocity_magnitude(list, object, p) > 0.0,
        None => false,
    };
    let exhaust = crate::art::condition_bit("JETEXHAUST");
    if moving && jet_state(list, object, module).allow_air_loco {
        list.objects[object].module_conditions |= exhaust;
    } else {
        list.objects[object].module_conditions &= !exhaust;
    }
    let attacking = list.objects[object].status & status_bit("IS_ATTACKING") != 0;
    let jet = jet_state_mut(list, object, module);
    if attacking {
        jet.attack_loco_expire_frame = now + data.attack_locomotor_persist_time;
        jet.attackers_miss_expire_frame = now + data.attackers_miss_persist_time;
    } else {
        if jet.attack_loco_expire_frame != 0 && now >= jet.attack_loco_expire_frame {
            jet.attack_loco_expire_frame = 0;
        }
        if jet.attackers_miss_expire_frame != 0 && now >= jet.attackers_miss_expire_frame {
            jet.attackers_miss_expire_frame = 0;
        }
    }
    if jet.attack_loco_expire_frame != 0 {
        choose_set(list, ctx, object, module, data.attacking_locomotor);
    } else if jet.use_special_return_loco {
        choose_set(list, ctx, object, module, data.returning_locomotor);
    }
    update(list, ctx, object, module)?;
    Ok(UPDATE_SLEEP_NONE)
}

/// `AIUpdateInterface::getSneakyTargetingOffset`, which only
/// `JetAIUpdate` overrides: while its attackers-miss time runs, a jet's
/// attackers aim `SneakyOffsetWhenAttacking` along its facing, in the
/// plane (`reference/ea-JetAIUpdate.cpp:2081-2100`). Anything else has
/// none.
pub(crate) fn sneaky_targeting_offset(
    list: &ObjectList,
    now: u32,
    object: usize,
) -> Option<[f32; 3]> {
    let module = ai_module(list, object)?;
    let jet = ai(list, object, module).jet.as_ref()?;
    if jet.attackers_miss_expire_frame == 0 || now >= jet.attackers_miss_expire_frame {
        return None;
    }
    let dir = unit_direction_2d(&list.objects[object]);
    Some([
        dir[0] * jet.sneaky_offset_when_attacking,
        dir[1] * jet.sneaky_offset_when_attacking,
        0.0,
    ])
}

pub(crate) fn is_reloading(list: &ObjectList, object: usize, module: usize) -> bool {
    matches!(
        ai(list, object, module).machine.as_ref().map(|m| &m.state),
        Some(AiStateId::ReloadAmmo { .. })
    )
}

/// `JetAIUpdate::getProducerLocation`: the producer's location is kept
/// (its own without one), and with no parking place reserved (a jet placed
/// on the map, or spawned by a script) it may fly, on its normal
/// locomotors, or else it taxis.
pub(super) fn get_producer_location(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    if jet_state(list, object, module).has_producer_location {
        return;
    }
    let o = &list.objects[object];
    let id = o.id;
    let location = list
        .find(o.producer)
        .map_or(o.position, |a| list.objects[a].position);
    let pp = get_pp(list, ctx, o.producer);
    let allow_air = !has_reserved_space(list, pp, id);
    let jet = jet_state_mut(list, object, module);
    jet.producer_location = location;
    jet.allow_air_loco = allow_air;
    jet.has_producer_location = true;
    // On the ground it stays taxiing, as JetAIUpdate::chooseLocomotorSet
    // insists.
    choose_set(list, ctx, object, module, LOCOMOTORSET_NORMAL);
}

/// `JetAIUpdate::onDelete`: its place and any runway it held at its
/// airfield or flight deck are given up.
pub(crate) fn on_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let id = list.objects[object].id;
    if let Some(pp) = get_pp(list, ctx, list.objects[object].producer) {
        release_parking_space(list, ctx, pp, id)?;
        release_runway(list, ctx, pp, id)?;
    }
    Ok(())
}

/// `aiDoCommand` before the base's, for a jet: whether the jet took the
/// command to itself. Taking off or landing it waits; so does an order to
/// idle while reloading. An order to idle in the air sends it back to base.
/// Parked, it keeps the command for after it takes off, unless it is to
/// idle or leave a factory. A flight deck is a stump: it keeps the order
/// it would propagate and never runs the base AI. The caller has asked
/// `isAllowedToRespondToAiCommands`.
pub(crate) fn intercept_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    source: CommandSource,
) -> io::Result<bool> {
    // `AssaultTransportAIUpdate::aiDoCommand`'s default arm: any other
    // command from outside the AI resets the transport's orders before the
    // base dispatch. The attack-move and attack-object entries record their
    // own order first, and `aiIdle` also calls the members back.
    if !matches!(
        command,
        AiCommand::Idle | AiCommand::AttackMove(_) | AiCommand::AttackObject { .. }
    ) {
        super::moving::assault_transport_command(
            list,
            object,
            module,
            source,
            super::moving::AssaultCommand::Other,
        );
    }
    if ai(list, object, module).dozer.is_some() {
        // `DozerAIUpdate::aiDoCommand` and `WorkerAIUpdate::aiDoCommand`:
        // any command stops it showing it builds. The default arm (repair
        // and resume construction have their own and never come here) from
        // a player cancels the task it is doing and resets its dozer
        // machine; the base command follows.
        list.objects[object].module_conditions &=
            !crate::art::condition_bit("ACTIVELY_CONSTRUCTING");
        if source == CommandSource::Player {
            super::dozer::player_command_cancels_task(list, ctx, object, module)?;
        }
    }
    if !super::deliver::is_accepting_commands(list, object, module) {
        return Ok(true);
    }
    // `HackInternetAIUpdate::aiDoCommand`: while hacking or packing, a
    // command waits for the pack.
    if super::hack::intercept_pending(list, ctx, object, module, command.clone(), source)? {
        return Ok(true);
    }
    if ai(list, object, module).chinook.is_some() {
        return super::chinook::intercept_command(list, ctx, object, module, command, source);
    }
    if ai(list, object, module).flight_deck.is_some() {
        // `FlightDeckBehavior::aiDoCommand`: only a command from outside
        // the AI changes the deck's designated command, and the base class
        // AI is never extended. Of the commands the original records, only
        // a guard position, an attack position, an object attack, an
        // attack move and idle keep one; anything else resets it.
        crate::flight_deck::ai_do_command(list, ctx, object, module, command, source)?;
        return Ok(true);
    }
    if ai(list, object, module).jet.is_none() {
        return Ok(false);
    }
    get_producer_location(list, ctx, object, module);
    let is_idle_command = command == AiCommand::Idle;
    let leaves_factory = matches!(
        command,
        AiCommand::FollowPath {
            exit_production: true,
            ..
        }
    );
    let command_kind = command.clone();
    let jet = jet_state_mut(list, object, module);
    jet.most_recent_command = Some((command, source));
    if jet.takeoff_in_progress || jet.landing_in_progress {
        jet.has_pending_command = true;
        return Ok(true);
    }
    if is_idle_command && is_reloading(list, object, module) {
        jet_state_mut(list, object, module).has_pending_command = true;
        return Ok(true);
    }
    if is_idle_command
        && list.objects[object].status & OBJECT_STATUS_AIRBORNE_TARGET != 0
        && !is_helipad_craft(list, ctx, object)
    {
        exit_state_to_clear(list, ctx, object, module)?;
        ai_mut(list, object, module).last_command_source = CommandSource::Ai;
        set_state(list, ctx, object, module, Next::ReturningForLanding)?;
        return Ok(true);
    }
    if !jet_state(list, object, module).allow_air_loco && !is_idle_command && !leaves_factory {
        jet_state_mut(list, object, module).has_pending_command = true;
        exit_state_to_clear(list, ctx, object, module)?;
        ai_mut(list, object, module).last_command_source = CommandSource::Ai;
        set_state(
            list,
            ctx,
            object,
            module,
            Next::AwaitClearance { landing: false },
        )?;
        return Ok(true);
    }
    // A guard or a hunt may be interrupted to reload and resumed after.
    let interruptible = matches!(
        command_kind,
        AiCommand::Guard(..) | AiCommand::Hunt | AiCommand::GuardRetaliate { .. }
    );
    let jet = jet_state_mut(list, object, module);
    jet.allow_interrupt_for_reload = interruptible;
    jet.has_pending_command = false;
    Ok(false)
}

/// `m_mostRecentCommand.reconstitute` and `aiDoCommand`. The reconstituted
/// command goes back through `JetAIUpdate::aiDoCommand`: the gate runs
/// again, the command is stored again, and a jet that still may not fly or
/// is taking off keeps it pending rather than running the base order.
fn do_recent_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let Some((command, source)) = jet_state(list, object, module).most_recent_command.clone()
    else {
        return Ok(());
    };
    if !super::face::allowed_to_respond(list, ctx, object, module, source) {
        return Ok(());
    }
    if intercept_command(list, ctx, object, module, command.clone(), source)? {
        return Ok(());
    }
    do_command(list, ctx, object, module, command, source)
}

/// `AICommandParms::reconstitute` and `aiDoCommand`.
pub(super) fn do_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    source: CommandSource,
) -> io::Result<()> {
    match command {
        AiCommand::Idle => crate::ai_player::ai_idle_from(list, ctx, object, source),
        AiCommand::HackInternet => super::hack::ai_hack_internet(list, ctx, object, module, source),
        AiCommand::MoveTo(pos) => {
            ai_move_to_position_even_if_sleeping(list, ctx, object, module, pos, source)
        }
        AiCommand::FollowPathAppend(pos) => {
            super::moving::ai_follow_path_append(list, ctx, object, module, pos, source)
        }
        AiCommand::MoveToObject(goal) => match list.find(goal) {
            Some(goal) => ai_move_to_object(list, ctx, object, module, goal, source),
            None => Ok(()),
        },
        AiCommand::FollowPath {
            path,
            ignore,
            exit_production,
        } => ai_follow_path(
            list,
            ctx,
            object,
            module,
            path,
            ignore,
            source,
            exit_production,
        ),
        AiCommand::FollowWaypointPath(waypoint) => {
            ai_follow_waypoint_path(list, ctx, object, module, waypoint, source)
        }
        AiCommand::AttackMove(pos) => {
            ai_attack_move_to_position(list, ctx, object, module, pos, source)
        }
        AiCommand::Hunt => super::hunt::ai_hunt(list, ctx, object, module, source),
        AiCommand::AttackFollowWaypointPath {
            waypoint,
            as_team,
            max_shots,
        } => super::moving::ai_attack_follow_waypoint_path(
            list, ctx, object, module, waypoint, as_team, max_shots, source,
        ),
        AiCommand::AttackTeam { team, max_shots } => {
            super::hunt::ai_attack_team(list, ctx, object, module, team, max_shots, source)
        }
        AiCommand::Guard(target, mode) => {
            super::guard::ai_guard(list, ctx, object, module, target, mode, source)
        }
        AiCommand::GuardRetaliate { victim, position } => {
            super::guard::ai_guard_retaliate(list, ctx, object, module, victim, position, source)
        }
        AiCommand::GuardTunnelNetwork(mode) => {
            super::tunnel_guard::ai_guard_tunnel_network(list, ctx, object, module, mode, source)
        }
        AiCommand::Wander { waypoint, panic } => {
            super::wander::ai_wander(list, ctx, object, module, waypoint, panic, source)
        }
        AiCommand::WanderInPlace => {
            super::wander::ai_wander_in_place(list, ctx, object, module, source)
        }
        AiCommand::FollowWaypointPathExact { waypoint, as_team } => {
            super::wander::ai_follow_waypoint_path_exact(
                list, ctx, object, module, waypoint, as_team, source,
            )
        }
        AiCommand::FollowWaypointPathAsTeam(waypoint) => {
            super::moving::ai_follow_waypoint_path_as_team(
                list, ctx, object, module, waypoint, source,
            )
        }
        AiCommand::Enter(goal) => match list.find(goal) {
            Some(goal) => ai_enter(list, ctx, object, module, goal, source),
            None => Ok(()),
        },
        AiCommand::Exit { target } => {
            super::deliver::ai_exit_from(list, ctx, object, module, source, target)
        }
        AiCommand::AttackPosition { pos, max_shots } => {
            super::chase::ai_attack_position(list, ctx, object, module, pos, max_shots, source)
        }
        AiCommand::CombatDrop { target, pos } => super::combat_drop::private_combat_drop(
            list,
            ctx,
            object,
            module,
            list.find(target),
            pos,
            source,
        ),
        AiCommand::AttackArea(area) => {
            super::hunt::ai_attack_area(list, ctx, object, module, area, source)
        }
        AiCommand::AttackObject {
            victim,
            max_shots,
            force,
        } => match list.find(victim) {
            // A stored `AICMD_FORCE_ATTACK_OBJECT` is replayed as one, so a
            // jet ordered to force-attack keeps `ATTACK_CONTINUED_TARGET_FORCED`.
            Some(victim) if force => attack::ai_force_attack_object_with_max_shots(
                list,
                ctx,
                object,
                module,
                victim,
                max_shots.unwrap_or(crate::weapon::NO_MAX_SHOTS_LIMIT),
                source,
            ),
            Some(victim) => match max_shots {
                Some(shots) => attack::ai_attack_object_with_max_shots(
                    list, ctx, object, module, victim, shots, source,
                ),
                None => attack::attack_object_from(list, ctx, object, module, victim, source),
            },
            None => Ok(()),
        },
        AiCommand::MoveAwayFromUnit(unit) => match list.find(unit) {
            Some(unit) => ai_move_away_from_unit(list, ctx, object, module, unit),
            None => Ok(()),
        },
        AiCommand::FaceObject(target) => {
            super::face::ai_face_object(list, ctx, object, module, target, source)
        }
        AiCommand::FacePosition(pos) => {
            super::face::ai_face_position(list, ctx, object, module, pos, source)
        }
        AiCommand::GetRepaired(depot) => {
            super::chinook::private_get_repaired_base(list, ctx, object, module, depot, source)
        }
        AiCommand::GetHealed(heal_pad) => {
            super::moving::private_get_healed(list, ctx, object, module, heal_pad, source)
        }
        AiCommand::Evacuate => super::evacuate::ai_evacuate(list, ctx, object, module, source),
        AiCommand::Dock(dock) => match list.find(dock) {
            Some(dock) => super::docking::ai_dock(list, ctx, object, module, dock, source),
            None => Ok(()),
        },
    }
}

/// `privateFollowPath` of a path out of a factory: the jet taxis from its
/// hangar, and a helicopter takes off.
pub(crate) fn follow_exit_production_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    ignore: ObjectId,
    source: CommandSource,
) -> io::Result<()> {
    exit_state_to_clear(list, ctx, object, module)?;
    let state = ai_mut(list, object, module);
    if ignore != INVALID_ID {
        state.ignore_obstacle = ignore;
    }
    state.last_command_source = source;
    let next = if is_helipad_craft(list, ctx, object) {
        Next::AwaitClearance { landing: false }
    } else {
        Next::TaxiFromHangar
    };
    set_state(list, ctx, object, module, next)
}

/// `notifyVictimIsDead`: a jet with a runway to land on heads back now.
pub(crate) fn notify_victim_is_dead(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    if ai(list, object, module).jet.is_none() {
        return;
    }
    if jet_data(list, ctx, object, module).needs_runway {
        jet_state_mut(list, object, module).return_to_base_frame = ctx.frame;
    }
}

/// `isAllowedToMoveAwayFromUnit`: not parked, nor landing or taking off.
pub(crate) fn is_allowed_to_move_away(list: &ObjectList, object: usize, module: usize) -> bool {
    ai(list, object, module).jet.as_ref().is_none_or(|jet| {
        jet.allow_air_loco && !jet.takeoff_in_progress && !jet.landing_in_progress
    })
}

/// `findSuitableAirfield`: the closest allied airfield built and not sold,
/// with a parking place, on the same side of the map's edge as the jet.
/// The parking place filter reserves a space at each one it allows as it
/// searches, before the map status filter, so one found further off, or
/// refused for its map status, may keep a space it never uses.
fn find_suitable_airfield(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<Option<usize>> {
    let id = list.objects[object].id;
    let suitable = |list: &ObjectList, other: usize| {
        let a = &list.objects[other];
        is_kind_of(&ctx.things.templates[a.template], "FS_AIRFIELD")
            && a.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) == 0
            && !a.effectively_dead
            && relationship(list, ctx, object, other) == Relationship::Allies
    };
    // What the filter's reservations would purge and build first.
    let slots: Vec<usize> = list.slots().collect();
    for other in slots {
        if list.is_live(other) && suitable(list, other) {
            if let Some(ParkingPlace::Airfield(a, m)) = get_pp(list, ctx, list.objects[other].id) {
                parking_place::purge_dead(list, ctx, a, m)?;
            }
        }
    }
    let mut reserved = Vec::new();
    let pos = list.objects[object].position;
    let off_map = list.objects[object].off_map;
    let closest = closest_object_to_position(list, pos, HUGE_DIST, |other| {
        if !suitable(list, other) {
            return Ok(false);
        }
        // `PartitionFilterHasParkingPlace` reserves before the last filter,
        // `PartitionFilterSameMapStatus`, refuses an airfield on the other
        // side of the map's edge from the jet.
        let same_map = list.objects[other].off_map == off_map;
        match get_pp(list, ctx, list.objects[other].id) {
            Some(ParkingPlace::Airfield(a, m)) => {
                if parking_place::can_reserve_space(list, a, m, id) {
                    reserved.push(ParkingPlace::Airfield(a, m));
                    Ok(same_map)
                } else {
                    Ok(false)
                }
            }
            Some(pp @ ParkingPlace::FlightDeck(deck, m)) => {
                let reserved_here = ai(list, deck, m)
                    .flight_deck
                    .as_ref()
                    .is_some_and(|d| flight_deck::has_reserved_space(d, id))
                    || flight_deck::has_available_space_for(list, deck, m);
                if reserved_here {
                    reserved.push(pp);
                    Ok(same_map)
                } else {
                    Ok(false)
                }
            }
            None => Ok(false),
        }
    })?;
    for pp in reserved {
        reserve_space(list, ctx, pp, id, 0.0)?;
    }
    Ok(closest)
}

/// `StateMachine::setState`: the state it is in exits and the next enters,
/// and one that ends on entering goes on to the state it ends in.
///
/// A locked machine refuses (ea-StateMachine.cpp:542-552), and
/// `AIUpdateInterface::update` locks it as it enters `AI_DEAD`
/// (ea-AIUpdate.cpp:1109-1114). So a dead jet that `JetAIUpdate::update`
/// would send back to reload keeps its dead state, with no path and no
/// thrust toward an airfield, though the flags set before the call stick.
fn set_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    mut next: Next,
) -> io::Result<()> {
    if matches!(
        ai(list, object, module).machine.as_ref().map(|m| &m.state),
        Some(AiStateId::Dead)
    ) {
        return Ok(());
    }
    let needs_runway = jet_data(list, ctx, object, module).needs_runway;
    loop {
        exit_state_to_clear(list, ctx, object, module)?;
        choose_taxi_set_if_landed(list, ctx, object, module);
        ai_mut(list, object, module)
            .machine
            .as_mut()
            .expect("a machine")
            .sleep_till = 0;
        if next == Next::Idle {
            enter_idle(list, ctx, object, module);
            return Ok(());
        }
        let (success, failure) = transitions(next, needs_runway);
        match on_enter(list, ctx, object, module, next, needs_runway)? {
            Step::Continue => return Ok(()),
            Step::Success => next = success,
            Step::Failure => next = failure,
        }
    }
}

/// What a helicopter's landing `onExit` left to do.
fn choose_taxi_set_if_landed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    if std::mem::take(&mut jet_state_mut(list, object, module).choose_taxi_set) {
        choose_set(list, ctx, object, module, LOCOMOTORSET_TAXIING);
    }
}

fn on_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    next: Next,
    needs_runway: bool,
) -> io::Result<Step> {
    match next {
        Next::Idle => unreachable!("idle is entered by the machine"),
        Next::ReturningForLanding => enter_returning_for_landing(list, ctx, object, module),
        Next::ReturnToDeadAirfield => enter_return_to_dead_airfield(list, ctx, object, module),
        Next::CirclingDeadAirfield => enter_circling(list, ctx, object, module),
        Next::AwaitClearance { landing } => {
            // A helicopter's machine has a SuccessState for this.
            if !needs_runway {
                return Ok(Step::Success);
            }
            *machine_state_mut(list, object, module) = AiStateId::AwaitingRunway { landing };
            let jet = jet_state_mut(list, object, module);
            jet.takeoff_in_progress = !landing;
            jet.landing_in_progress = landing;
            jet.allow_circling = true;
            Ok(Step::Continue)
        }
        Next::TakingOff | Next::Landing => {
            let landing = next == Next::Landing;
            if needs_runway {
                enter_jet_flight(list, ctx, object, module, landing)
            } else {
                enter_heli_flight(list, ctx, object, module, landing)
            }
        }
        Next::TaxiToTakeoff => enter_taxi(list, ctx, object, module, TaxiMode::FromParking),
        Next::TaxiFromLanding => enter_taxi(list, ctx, object, module, TaxiMode::ToParking),
        Next::TaxiFromHangar => enter_taxi(list, ctx, object, module, TaxiMode::FromHangar),
        Next::PauseBeforeTakeoff => enter_pause(list, ctx, object, module),
        Next::ParkOrient => enter_park_orient(list, ctx, object, module),
        Next::ReloadAmmo => enter_reload(list, ctx, object, module),
    }
}

fn current_state(list: &ObjectList, object: usize, module: usize) -> Next {
    match &ai(list, object, module)
        .machine
        .as_ref()
        .expect("a machine")
        .state
    {
        AiStateId::ReturningForLanding(_) => Next::ReturningForLanding,
        AiStateId::ReturnToDeadAirfield(_) => Next::ReturnToDeadAirfield,
        AiStateId::CirclingDeadAirfield { .. } => Next::CirclingDeadAirfield,
        AiStateId::AwaitingRunway { landing } => Next::AwaitClearance { landing: *landing },
        AiStateId::JetFlight(state) => {
            if state.landing {
                Next::Landing
            } else {
                Next::TakingOff
            }
        }
        AiStateId::HeliFlight(state) => {
            if state.landing {
                Next::Landing
            } else {
                Next::TakingOff
            }
        }
        AiStateId::Taxi(state) => match state.mode {
            TaxiMode::ToParking => Next::TaxiFromLanding,
            TaxiMode::FromParking => Next::TaxiToTakeoff,
            TaxiMode::FromHangar => Next::TaxiFromHangar,
        },
        AiStateId::PauseBeforeTakeoff(_) => Next::PauseBeforeTakeoff,
        AiStateId::ParkOrient => Next::ParkOrient,
        AiStateId::ReloadAmmo { .. } => Next::ReloadAmmo,
        _ => unreachable!("a jet's state"),
    }
}

/// `StateMachine::updateStateMachine` of a jet's own states.
pub(super) fn update_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let state = current_state(list, object, module);
    let needs_runway = jet_data(list, ctx, object, module).needs_runway;
    let step = match state {
        Next::Idle => unreachable!("a jet's state"),
        Next::ReturningForLanding | Next::ReturnToDeadAirfield => {
            match internal_move_status(list, ctx, object, module)? {
                MoveStatus::Continue => Step::Continue,
                MoveStatus::Arrived => Step::Success,
                MoveStatus::Failed => Step::Failure,
            }
        }
        Next::CirclingDeadAirfield => update_circling(list, ctx, object, module)?,
        Next::AwaitClearance { landing } => update_awaiting(list, ctx, object, module, landing)?,
        Next::TakingOff | Next::Landing => {
            if needs_runway {
                update_jet_flight(list, ctx, object, module)?
            } else {
                update_heli_flight(list, ctx, object, module)?
            }
        }
        Next::TaxiToTakeoff | Next::TaxiFromLanding | Next::TaxiFromHangar => {
            if list.objects[object].effectively_dead {
                Step::Failure
            } else {
                let mode = match &ai(list, object, module)
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .state
                {
                    AiStateId::Taxi(state) => state.mode,
                    _ => unreachable!("a taxi"),
                };
                if matches!(mode, TaxiMode::ToParking | TaxiMode::FromHangar) {
                    append_best_parking_assignment(list, ctx, object, module)?;
                }
                match internal_move_status(list, ctx, object, module)? {
                    MoveStatus::Continue => Step::Continue,
                    MoveStatus::Arrived => Step::Success,
                    MoveStatus::Failed => Step::Failure,
                }
            }
        }
        Next::PauseBeforeTakeoff => update_pause(list, ctx, object, module)?,
        Next::ParkOrient => update_park_orient(list, ctx, object, module)?,
        Next::ReloadAmmo => update_reload(list, ctx, object, module)?,
    };
    let (success, failure) = transitions(state, needs_runway);
    match step {
        Step::Continue => Ok(()),
        Step::Success => set_state(list, ctx, object, module, success),
        Step::Failure => set_state(list, ctx, object, module, failure),
    }
}

/// Each state's `onExit`, the machine left idle by its caller.
pub(super) fn on_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let state = current_state(list, object, module);
    let needs_runway = jet_data(list, ctx, object, module).needs_runway;
    let jet = jet_state_mut(list, object, module);
    match state {
        Next::Idle => {}
        Next::ReturningForLanding | Next::ReturnToDeadAirfield => {
            ending_move(ai_mut(list, object, module));
        }
        Next::CirclingDeadAirfield => {}
        Next::AwaitClearance { .. } => {
            jet.takeoff_in_progress = false;
            jet.landing_in_progress = false;
            jet.allow_circling = false;
        }
        Next::TakingOff | Next::Landing => {
            let landing = state == Next::Landing;
            let dead = list.objects[object].effectively_dead;
            if needs_runway {
                exit_follow_path(ai_mut(list, object, module));
            }
            let jet = jet_state_mut(list, object, module);
            jet.takeoff_in_progress = false;
            jet.landing_in_progress = false;
            set_locomotor_flags(list, object, module, 0, PRECISE_Z_POS | ULTRA_ACCURATE);
            // Not if dead: it may fight with JetSlowDeathBehavior.
            if !dead {
                set_max_lift(list, object, module, BIGNUM);
            }
            ai_mut(list, object, module).ignore_obstacle = INVALID_ID;
            let id = list.objects[object].id;
            let pp = get_pp(list, ctx, list.objects[object].producer);
            let keeps = jet_data(list, ctx, object, module).keeps_parking_space_when_airborne;
            if !landing && !keeps {
                if let Some(pp) = pp {
                    release_parking_space(list, ctx, pp, id)?;
                }
            }
            // Only `JetTakeoffOrLandingState::onExit` releases the runway
            // and turns the afterburners off;
            // `HeliTakeoffOrLandingState::onExit` does neither.
            if needs_runway {
                if let Some(pp) = pp {
                    release_runway(list, ctx, pp, id)?;
                }
                list.objects[object].module_conditions &=
                    !crate::art::condition_bit("JETAFTERBURNER");
                afterburner_sound(list, ctx, object, false);
            }
            if !needs_runway && landing {
                let jet = jet_state_mut(list, object, module);
                jet.allow_air_loco = false;
                jet.choose_taxi_set = true;
            }
        }
        Next::TaxiToTakeoff | Next::TaxiFromLanding | Next::TaxiFromHangar => {
            set_locomotor_flags(
                list,
                object,
                module,
                0,
                PRECISE_Z_POS | ULTRA_ACCURATE | ALLOW_INVALID_POSITION,
            );
            let jet = jet_state_mut(list, object, module);
            jet.takeoff_in_progress = false;
            jet.landing_in_progress = false;
            jet.taxi_in_progress = false;
            exit_out_of_the_way(list, object, module);
        }
        Next::PauseBeforeTakeoff | Next::ParkOrient => {
            jet.takeoff_in_progress = false;
            jet.landing_in_progress = false;
            if state == Next::ParkOrient {
                ai_mut(list, object, module).ignore_obstacle = INVALID_ID;
            }
        }
        Next::ReloadAmmo => {
            jet.takeoff_in_progress = false;
            jet.landing_in_progress = false;
        }
    }
    Ok(())
}

/// `JetOrHeliReturnForLandingState::onEnter`: a dead producer is forgotten
/// and a suitable airfield found, or else it fails. A helicopter heads for
/// its landing place; a jet reserves a space and heads for the runway's
/// approach, or a parking space if it needs no runway.
fn enter_returning_for_landing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let state = new_move_to(list, object, module, [0.0; 3], false);
    *machine_state_mut(list, object, module) = AiStateId::ReturningForLanding(state);
    let mut pp = get_pp(list, ctx, list.objects[object].producer);
    if pp.is_none() {
        list.objects[object].producer = INVALID_ID;
        if let Some(airfield) = find_suitable_airfield(list, ctx, object)? {
            pp = get_pp(list, ctx, list.objects[airfield].id);
            if pp.is_some() {
                list.objects[object].producer = list.objects[airfield].id;
            }
        }
    }
    let Some(pp) = pp else {
        return Ok(Step::Failure);
    };
    let goal = if is_helipad_craft(list, ctx, object) {
        jet_state(list, object, module).landing_pos_for_helipad
    } else {
        let data = jet_data(list, ctx, object, module);
        let id = list.objects[object].id;
        let Some(info) = reserve_space(list, ctx, pp, id, data.parking_offset)? else {
            return Ok(Step::Failure);
        };
        if data.needs_runway {
            info.runway_approach
        } else {
            info.parking_space
        }
    };
    let mut state = new_move_to(list, object, module, goal, false);
    internal_on_enter(list, ctx, object, module, &mut state)?;
    *machine_state_mut(list, object, module) = AiStateId::ReturningForLanding(state);
    Ok(Step::Continue)
}

/// `JetOrHeliReturningToDeadAirfieldState::onEnter`: a move to where the
/// producer was, or where the jet first stood.
fn enter_return_to_dead_airfield(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let goal = jet_state(list, object, module).producer_location;
    let mut state = new_move_to(list, object, module, goal, true);
    internal_on_enter(list, ctx, object, module, &mut state)?;
    *machine_state_mut(list, object, module) = AiStateId::ReturnToDeadAirfield(state);
    Ok(Step::Continue)
}

/// `JetOrHeliCirclingDeadAirfieldState::onEnter`: placed on the map and not
/// out of ammo, it goes back to idle. It stays where it is. The low fuel
/// voice is the client's.
fn enter_circling(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    if !is_out_of_special_reload_ammo(list, ctx, object)
        && list.objects[object].producer == INVALID_ID
    {
        return Ok(Step::Failure);
    }
    *machine_state_mut(list, object, module) = AiStateId::CirclingDeadAirfield {
        check_airfield: HOW_OFTEN_TO_CHECK,
    };
    set_locomotor_goal_none(list, object, module);
    Ok(Step::Continue)
}

/// `JetOrHeliCirclingDeadAirfieldState::update`: out of ammo it takes
/// damage for it, and looks for a new airfield every second.
fn update_circling(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    set_locomotor_goal_none(list, object, module);
    let rate = jet_data(list, ctx, object, module).out_of_ammo_damage_per_second;
    if rate > 0.0 {
        let amount = rate * (1.0 / 30.0) * crate::body::max_health(&list.objects[object]);
        crate::death::damage_unresistable(list, ctx, object, amount)?;
    }
    let AiStateId::CirclingDeadAirfield { check_airfield } =
        machine_state_mut(list, object, module)
    else {
        return Ok(Step::Continue);
    };
    *check_airfield -= 1;
    if *check_airfield <= 0 {
        *check_airfield = HOW_OFTEN_TO_CHECK;
        if let Some(airfield) = find_suitable_airfield(list, ctx, object)? {
            list.objects[object].producer = list.objects[airfield].id;
            return Ok(Step::Success);
        }
    }
    Ok(Step::Continue)
}

/// `JetAwaitingRunwayState::update`: with no airfield it goes on, the
/// retail way. It needs a space to reserve a runway; without a runway it
/// waits. A deck jet taking off that cannot get a runway moves forward to
/// the best space its carrier offers, as the front row is the only place a
/// takeoff may start.
fn update_awaiting(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    landing: bool,
) -> io::Result<Step> {
    if list.objects[object].effectively_dead {
        return Ok(Step::Failure);
    }
    let Some(pp) = get_pp(list, ctx, list.objects[object].producer) else {
        return Ok(Step::Success);
    };
    let id = list.objects[object].id;
    let offset = jet_data(list, ctx, object, module).parking_offset;
    if reserve_space(list, ctx, pp, id, offset)?.is_none() {
        return Ok(Step::Failure);
    }
    if reserve_runway(list, ctx, pp, id, landing)? {
        return Ok(Step::Success);
    }
    let on_deck = list.objects[object].status & crate::death::status_bit("DECK_HEIGHT_OFFSET") != 0;
    if on_deck && !landing {
        if let ParkingPlace::FlightDeck(deck, deck_module) = pp {
            if let Some(best) =
                flight_deck::calc_best_parking_assignment(list, deck, deck_module, id)?
            {
                // `calcBestParkingAssignment` only does anything, and only
                // returns true, when the jet is actually promoted forward.
                if best.promoted {
                    let producer = list.objects[object].producer;
                    let jet = jet_state_mut(list, object, module);
                    jet.taxi_in_progress = true;
                    jet.allow_air_loco = false;
                    choose_set(list, ctx, object, module, LOCOMOTORSET_TAXIING);
                    let pos = list.objects[object].position;
                    super::moving::destroy_path(list, object, module);
                    ai_mut(list, object, module).path = Some(taxi_path(pos, &[best.pos]));
                    set_locomotor_flags(
                        list,
                        object,
                        module,
                        PRECISE_Z_POS | ULTRA_ACCURATE | ALLOW_INVALID_POSITION,
                        0,
                    );
                    ai_mut(list, object, module).ignore_obstacle = producer;
                }
            }
        }
    }
    set_locomotor_goal_none(list, object, module);
    Ok(Step::Continue)
}

/// `JetTakeoffOrLandingState::onEnter`: flying now, on normal locomotors,
/// with a precise height. Landing it slows to its least speed down the
/// runway from the approach; taking off it has no lift at first and heads
/// off the end of the runway. No airfield skips this, the retail way.
fn enter_jet_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    landing: bool,
) -> io::Result<Step> {
    if list.objects[object].effectively_dead {
        return Ok(Step::Failure);
    }
    let jet = jet_state_mut(list, object, module);
    jet.takeoff_in_progress = !landing;
    jet.landing_in_progress = landing;
    jet.allow_air_loco = true;
    choose_set(list, ctx, object, module, LOCOMOTORSET_NORMAL);
    set_max_lift(list, object, module, BIGNUM);
    let damage = crate::body::damage_state(list, object);
    let state = ai_mut(list, object, module);
    let mut max_lift = 0.0;
    if let Some(current) = state.current_locomotor {
        let locomotor = &mut state.locomotor_set.locomotors[current];
        max_lift = super::locomotion::max_lift(ctx, locomotor, damage);
        if landing {
            locomotor.max_speed = super::template(ctx, locomotor).min_speed;
        } else {
            locomotor.max_lift = 0.0;
        }
    }
    set_locomotor_flags(list, object, module, PRECISE_Z_POS | ULTRA_ACCURATE, 0);
    let producer = list.objects[object].producer;
    ai_mut(list, object, module).ignore_obstacle = producer;
    let move_to = new_move_to(list, object, module, [0.0; 3], false);
    *machine_state_mut(list, object, module) = AiStateId::JetFlight(Box::new(JetFlightState {
        follow: crate::module::FollowPathState {
            move_to,
            exit_production: false,
            index: 0,
            adjust_final: false,
            retry_count: 10,
        },
        landing,
        max_lift,
        landing_sound_played: Default::default(),
    }));
    let Some(pp) = get_pp(list, ctx, producer) else {
        return Ok(Step::Success);
    };
    let id = list.objects[object].id;
    let offset = jet_data(list, ctx, object, module).parking_offset;
    let Some(info) = reserve_space(list, ctx, pp, id, offset)? else {
        return Ok(Step::Failure);
    };
    if landing && !reserve_runway(list, ctx, pp, id, landing)? {
        return Ok(Step::Failure);
    }
    let path = if landing {
        // A deck-height jet lands down its carrier's separate landing strip;
        // a land airfield lands the way it took off, in reverse.
        let on_deck =
            list.objects[object].status & crate::death::status_bit("DECK_HEIGHT_OFFSET") != 0;
        let landing_points = match pp {
            ParkingPlace::FlightDeck(deck, deck_module) if on_deck => {
                deck_landing_points(list, deck, deck_module, id)
            }
            _ => None,
        };
        match landing_points {
            Some((start, end)) => vec![info.runway_approach, start, end],
            None => vec![info.runway_approach, info.runway_end, info.runway_start],
        }
    } else {
        let mut end = info.runway_end;
        end[2] = info.runway_approach[2];
        vec![end, info.runway_exit]
    };
    ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine")
        .goal_path = path;
    let follow = follow_path_on_enter(list, ctx, object, module, false, false)?;
    *machine_state_mut(list, object, module) = AiStateId::JetFlight(Box::new(JetFlightState {
        follow,
        landing,
        max_lift,
        landing_sound_played: Default::default(),
    }));
    Ok(Step::Continue)
}

/// `JetTakeoffOrLandingState::update`'s `m_aircraftWheelScreech`: once the
/// jet is within `zSlop` (0.25) of the highest layer under it, raised by its
/// parking place's landing deck offset, the screech plays where it is. Only
/// pure terrain reads; the flag is client-only and never saved, as in the
/// original.
fn landing_screech(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let pos = list.objects[object].position;
    let layer = crate::ai::highest_layer_for_destination(list, ctx, pos)?;
    let mut ground = crate::ai::layer_height(list, ctx, pos[0], pos[1], layer)?;
    if let Some(ParkingPlace::FlightDeck(a, m) | ParkingPlace::Airfield(a, m)) =
        get_pp(list, ctx, list.objects[object].producer)
    {
        match module_data(list, ctx, a, m) {
            Some(ModuleData::ParkingPlaceBehavior(d)) => ground += d.landing_deck_height_offset,
            Some(ModuleData::FlightDeckBehavior(d)) => ground += d.landing_deck_height_offset,
            _ => {}
        }
    }
    if pos[2] - 0.25 <= ground {
        if let AiStateId::JetFlight(state) = machine_state_mut(list, object, module) {
            state.landing_sound_played.0 = true;
        }
        let id = list.objects[object].id;
        list.fx_events.push(crate::fx_events::FxEvent::MiscSound {
            field: "AircraftWheelScreech",
            object: id,
            only_for: None,
        });
    }
    Ok(())
}

/// `JetTakeoffOrLandingState::update`: landing it has all its lift; taking
/// off it asks its parking place to hand the runway to the next in line (a
/// carrier has none), and its lift grows, by the square, as it nears the end
/// of the runway. Landing, the wheels screech (for the client) the first
/// time it is within a quarter of the landing height.
fn update_jet_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    if list.objects[object].effectively_dead {
        return Ok(Step::Failure);
    }
    let AiStateId::JetFlight(state) = machine_state_mut(list, object, module) else {
        unreachable!("a jet's flight");
    };
    let (landing, max_lift, screeched) =
        (state.landing, state.max_lift, state.landing_sound_played.0);
    if landing {
        set_max_lift(list, object, module, BIGNUM);
        if !screeched {
            landing_screech(list, ctx, object, module)?;
        }
    } else {
        let id = list.objects[object].id;
        if let Some(pp) = get_pp(list, ctx, list.objects[object].producer) {
            transfer_runway_reservation(list, ctx, pp, id)?;
            if let Some(info) = pp_info(list, ctx, pp, id, 0.0)? {
                let pos = list.objects[object].position;
                let d = [0, 1, 2].map(|i| info.runway_end[i] - pos[i]);
                // The inlined `Coord3D::length` adds z² + y² before x²
                // (replay 00-31-22's MIG 1000 at frame 6873).
                let dist = (d[2] * d[2] + d[1] * d[1] + d[0] * d[0]).sqrt();
                let mut ratio = 1.0 - dist / info.runway_takeoff_dist;
                ratio *= ratio;
                let ratio = ratio.clamp(0.0, 1.0);
                set_max_lift(list, object, module, max_lift * ratio);
            }
        }
    }
    Ok(match follow_path_status(list, ctx, object, module)? {
        MoveStatus::Continue => Step::Continue,
        MoveStatus::Arrived => Step::Success,
        MoveStatus::Failed => Step::Failure,
    })
}

/// `HeliTakeoffOrLandingState::onEnter`: straight up from where it stands,
/// or down from over where it is to land.
fn enter_heli_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    landing: bool,
) -> io::Result<Step> {
    let jet = jet_state_mut(list, object, module);
    jet.takeoff_in_progress = !landing;
    jet.landing_in_progress = landing;
    jet.allow_air_loco = true;
    choose_set(list, ctx, object, module, LOCOMOTORSET_NORMAL);
    set_locomotor_flags(list, object, module, PRECISE_Z_POS | ULTRA_ACCURATE, 0);
    let producer = list.objects[object].producer;
    ai_mut(list, object, module).ignore_obstacle = producer;
    let pos = list.objects[object].position;
    *machine_state_mut(list, object, module) = AiStateId::HeliFlight(Box::new(HeliFlightState {
        path: [pos; 2],
        index: 0,
        landing,
    }));
    let Some(pp) = get_pp(list, ctx, producer) else {
        return Ok(Step::Success);
    };
    let parking_loc;
    let mut approach;
    if is_helipad_craft(list, ctx, object) {
        parking_loc = if landing {
            jet_state(list, object, module).landing_pos_for_helipad
        } else {
            pos
        };
        approach = parking_loc;
        let (a, m) = match pp {
            ParkingPlace::FlightDeck(a, m) | ParkingPlace::Airfield(a, m) => (a, m),
        };
        let (approach_height, landing_deck_height_offset) = match module_data(list, ctx, a, m) {
            Some(ModuleData::ParkingPlaceBehavior(d)) => {
                (d.approach_height, d.landing_deck_height_offset)
            }
            Some(ModuleData::FlightDeckBehavior(d)) => {
                (d.approach_height, d.landing_deck_height_offset)
            }
            _ => {
                return Err(unsupported(
                    "a helicopter's airfield has no parking place behavior",
                ))
            }
        };
        approach[2] += approach_height + landing_deck_height_offset;
    } else {
        let id = list.objects[object].id;
        let offset = jet_data(list, ctx, object, module).parking_offset;
        let Some(info) = reserve_space(list, ctx, pp, id, offset)? else {
            return Ok(Step::Failure);
        };
        parking_loc = info.parking_space;
        approach = parking_loc;
        approach[2] += info.runway_approach[2] - info.runway_end[2];
    }
    let path = if landing {
        [approach, parking_loc]
    } else {
        [parking_loc, approach]
    };
    *machine_state_mut(list, object, module) = AiStateId::HeliFlight(Box::new(HeliFlightState {
        path,
        index: 0,
        landing,
    }));
    Ok(Step::Continue)
}

/// `HeliTakeoffOrLandingState::update`: toward each point in turn, until
/// within three units of it.
fn update_heli_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    if list.objects[object].effectively_dead {
        return Ok(Step::Failure);
    }
    let AiStateId::HeliFlight(state) = machine_state_mut(list, object, module) else {
        unreachable!("a helicopter's flight");
    };
    let (landing, index) = (state.landing, state.index);
    let mut goal = state.path[index];
    if is_helipad_craft(list, ctx, object) || !landing {
        adjust_destination(list, ctx, object, &mut goal)?;
        update_goal(list, ctx, object, goal, LAYER_GROUND)?;
    }
    ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionExplicit(goal);
    let pos = list.objects[object].position;
    let d = [0, 1, 2].map(|i| pos[i] - goal[i]);
    let AiStateId::HeliFlight(state) = machine_state_mut(list, object, module) else {
        unreachable!("a helicopter's flight");
    };
    state.path[index] = goal;
    if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= 3.0 * 3.0 {
        state.index += 1;
    }
    Ok(if state.index >= 2 {
        Step::Success
    } else {
        Step::Continue
    })
}

/// `intersectInfiniteLine2D`.
fn intersect_infinite_line_2d(a: [f32; 3], ao: f32, c: [f32; 3], co: f32) -> Option<[f32; 2]> {
    let (bx, by) = (
        a[0] + iron_dunes_core::fast_math::x87_cos(ao),
        a[1] + iron_dunes_core::fast_math::x87_sin(ao),
    );
    let (dx, dy) = (
        c[0] + iron_dunes_core::fast_math::x87_cos(co),
        c[1] + iron_dunes_core::fast_math::x87_sin(co),
    );
    let denom = (bx - a[0]) * (dy - c[1]) - (by - a[1]) * (dx - c[0]);
    if denom == 0.0 {
        return None;
    }
    let r = ((a[1] - c[1]) * (dx - c[0]) - (a[0] - c[0]) * (dy - c[1])) / denom;
    Some([a[0] + r * (bx - a[0]), a[1] + r * (by - a[1])])
}

/// `Path::appendNode`s of a path made by hand, from where the jet stands.
fn taxi_path(pos: [f32; 3], points: &[[f32; 3]]) -> Path {
    let mut path = Path {
        cpop_countdown: MAX_CPOP,
        ..Path::default()
    };
    path.prepend_node(pos, LAYER_GROUND);
    path.is_optimized = true;
    for &point in points {
        path.append_at_tail(point, LAYER_GROUND);
    }
    path
}

/// `JetOrHeliTaxiState::onEnter`: on its taxiing locomotors, along a path
/// made by hand from the space's points, through units, with a precise
/// height. From landing, flares are reloaded at once (which needs nothing
/// yet, as none are ever used). No airfield skips this, the retail way.
fn enter_taxi(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    mode: TaxiMode,
) -> io::Result<Step> {
    let move_to = new_move_to(list, object, module, [0.0; 3], true);
    *machine_state_mut(list, object, module) = AiStateId::Taxi(TaxiState { move_to, mode });
    ai_mut(list, object, module).set_can_path_through_units(true);
    let jet = jet_state_mut(list, object, module);
    jet.takeoff_in_progress = mode != TaxiMode::ToParking;
    jet.landing_in_progress = mode == TaxiMode::ToParking;
    jet.taxi_in_progress = true;
    if mode == TaxiMode::ToParking {
        crate::countermeasures::reload(list, ctx, object);
    }
    let jet = jet_state_mut(list, object, module);
    jet.allow_air_loco = false;
    choose_set(list, ctx, object, module, LOCOMOTORSET_TAXIING);
    let producer = list.objects[object].producer;
    let Some(pp) = get_pp(list, ctx, producer) else {
        return Ok(Step::Success);
    };
    let id = list.objects[object].id;
    let offset = jet_data(list, ctx, object, module).parking_offset;
    let Some(info) = reserve_space(list, ctx, pp, id, offset)? else {
        return Ok(Step::Failure);
    };
    let mut intermed = None;
    let orient = super::locomotion::atan2(
        info.runway_prep[1] - info.parking_space[1],
        info.runway_prep[0] - info.parking_space[0],
    );
    if std_angle_diff(orient, info.parking_orientation)?.abs() > PI / 128.0 {
        intermed = intersect_infinite_line_2d(
            info.parking_space,
            info.parking_orientation,
            info.runway_prep,
            info.parking_orientation + PI / 2.0,
        )
        .map(|[x, y]| [x, y, (info.parking_space[2] + info.runway_prep[2]) * 0.5]);
    }
    let on_deck = list.objects[object].status & crate::death::status_bit("DECK_HEIGHT_OFFSET") != 0;
    let mut points = Vec::new();
    match mode {
        // A deck jet taxis over its runway's bones, then to wherever the best
        // assignment sends it: the carrier may promote it forward as it lands.
        // A land airfield with `LandingDeckHeightOffset` marks its jets the
        // same way, but its `getTaxiLocations` is NULL and its
        // `calcBestParkingAssignment` returns false without writing the point
        // EA then appends anyway; that `Coord3D` is uninitialised, so retail
        // has no defined path there.
        TaxiMode::ToParking if on_deck => {
            let ParkingPlace::FlightDeck(deck, m) = pp else {
                return Err(unsupported(
                    "a deck-height jet taxiing to parking at a land airfield is not ported: \
                     EA appends an uninitialised best-parking point",
                ));
            };
            if let Some(taxi) = flight_deck::taxi_locations(list, deck, m, id) {
                points.extend(taxi);
            }
            // We just landed; see if a better space forward is available
            // so it does not stop and pause at its initially assigned one.
            if let Some(best) = flight_deck::calc_best_parking_assignment(list, deck, m, id)? {
                points.push(best.pos);
            }
        }
        // A deck jet starts down the runway from its space, unless the runway
        // starts where it already stands. A deck-height jet whose producer is
        // a land airfield takes the same two points, as in EA.
        TaxiMode::FromParking if on_deck => {
            if info.runway_start != info.runway_prep {
                points.push(info.runway_start);
            }
        }
        // A carrier's jet comes up over its creation points but the first, to
        // its space. A promoted jet was reassigned a space under it, so it
        // drives straight to the new front prep instead. A deck-height jet
        // whose producer is a land airfield has no creation locations; EA
        // returns `STATE_FAILURE` there.
        TaxiMode::FromHangar if on_deck => {
            let reassigned = crate::death::status_bit("REASSIGN_PARKING");
            if list.objects[object].status & reassigned != 0 {
                list.objects[object].status &= !reassigned;
                points.push(info.runway_prep);
            } else {
                let ParkingPlace::FlightDeck(deck, m) = pp else {
                    return Ok(Step::Failure);
                };
                let creation =
                    flight_deck::creation_locations(list, deck, m, id).unwrap_or_default();
                points.extend(creation.into_iter().skip(1));
                points.push(info.runway_prep);
            }
        }
        TaxiMode::ToParking => {
            points.push(info.runway_prep);
            points.extend(intermed);
            points.push(info.parking_space);
        }
        TaxiMode::FromParking => {
            points.extend(intermed);
            points.push(info.runway_prep);
            points.push(info.runway_start);
        }
        TaxiMode::FromHangar => points.push(info.parking_space),
    }
    let pos = list.objects[object].position;
    super::moving::destroy_path(list, object, module);
    ai_mut(list, object, module).path = Some(taxi_path(pos, &points));
    set_locomotor_flags(
        list,
        object,
        module,
        PRECISE_Z_POS | ULTRA_ACCURATE | ALLOW_INVALID_POSITION,
        0,
    );
    ai_mut(list, object, module).ignore_obstacle = producer;
    let move_to = out_of_the_way_on_enter(list, ctx, object, module)?;
    *machine_state_mut(list, object, module) = AiStateId::Taxi(TaxiState { move_to, mode });
    Ok(Step::Continue)
}

/// `JetOrHeliTaxiState::onEnter`, for tests and later script or button
/// wiring: whether the state carries on rather than ending at once.
pub fn enter_taxi_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    mode: TaxiMode,
) -> io::Result<bool> {
    Ok(enter_taxi(list, ctx, object, module, mode)? == Step::Continue)
}

/// `JetOrHeliTaxiState::update`'s per-frame check: while taxiing to parking
/// or from the hangar, a deck jet whose best assignment moves it forward
/// appends that space's prep point to its path.
fn append_best_parking_assignment(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let Some(ParkingPlace::FlightDeck(deck, deck_module)) =
        get_pp(list, ctx, list.objects[object].producer)
    else {
        return Ok(());
    };
    let id = list.objects[object].id;
    if let Some(best) = flight_deck::calc_best_parking_assignment(list, deck, deck_module, id)? {
        if best.promoted {
            if let Some(path) = ai_mut(list, object, module).path.as_mut() {
                path.append_at_tail(best.pos, LAYER_GROUND);
            }
        }
    }
    Ok(())
}

/// `JetPauseBeforeTakeoffState::onEnter`, with `AIFaceState`'s: it faces
/// down the runway. No airfield or space skips this.
fn enter_pause(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    *machine_state_mut(list, object, module) =
        AiStateId::PauseBeforeTakeoff(PauseBeforeTakeoffState::default());
    let jet = jet_state_mut(list, object, module);
    jet.takeoff_in_progress = true;
    jet.landing_in_progress = false;
    let Some(pp) = get_pp(list, ctx, list.objects[object].producer) else {
        return Ok(Step::Success);
    };
    let id = list.objects[object].id;
    let offset = jet_data(list, ctx, object, module).parking_offset;
    let Some(info) = reserve_space(list, ctx, pp, id, offset)? else {
        return Ok(Step::Success);
    };
    let state = ai_mut(list, object, module);
    let can_turn = state
        .current_locomotor
        .is_some_and(|c| super::template(ctx, &state.locomotor_set.locomotors[c]).min_speed == 0.0);
    let machine = state.machine.as_mut().expect("a machine");
    machine.goal_position = info.runway_end;
    if let AiStateId::PauseBeforeTakeoff(pause) = &mut machine.state {
        pause.can_turn_in_place = can_turn;
    }
    Ok(Step::Continue)
}

/// `AIFaceState::update`, facing the machine's goal position: whether it
/// does, within about two degrees. Otherwise it turns in place to it, or
/// heads for it.
fn update_face(list: &mut ObjectList, object: usize, module: usize, can_turn: bool) -> bool {
    let machine = ai(list, object, module).machine.as_ref();
    let pos = machine.expect("a machine").goal_position;
    let o = &list.objects[object];
    let rel = relative_angle_2d(o, pos);
    if rel.abs() < 0.035 {
        return true;
    }
    let goal = if can_turn {
        LocomotorGoalType::Angle(o.orientation + rel)
    } else {
        LocomotorGoalType::PositionExplicit(pos)
    };
    ai_mut(list, object, module).locomotor_goal = goal;
    false
}

/// `findWaiter`: a jet on another runway still taxiing to take off, the
/// first of which is noted as waited for.
fn find_waiter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let Some(pp) = get_pp(list, ctx, list.objects[object].producer) else {
        return Ok(false);
    };
    let own = list.objects[object].id;
    for runway in 0..runway_count(list, pp) {
        let id = runway_reservation(list, ctx, pp, runway)?;
        let Some(other) = list.find(id) else {
            continue;
        };
        if id == own {
            continue;
        }
        let Some(other_ai) = ai_module(list, other) else {
            continue;
        };
        let taxiing = matches!(
            ai(list, other, other_ai).machine.as_ref().map(|m| &m.state),
            Some(AiStateId::Taxi(TaxiState {
                mode: TaxiMode::FromParking,
                ..
            }))
        );
        if taxiing {
            if let AiStateId::PauseBeforeTakeoff(pause) = machine_state_mut(list, object, module) {
                if pause.waited_for_taxi == INVALID_ID {
                    pause.waited_for_taxi = id;
                }
            }
            return Ok(true);
        }
    }
    Ok(false)
}

/// `JetPauseBeforeTakeoffState::update`, the retail way: facing all the
/// while, it waits for jets taxiing on other runways, then for its pause,
/// giving up its runway on the way, its afterburners on.
fn update_pause(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    if list.objects[object].effectively_dead {
        return Ok(Step::Failure);
    }
    let AiStateId::PauseBeforeTakeoff(pause) = machine_state_mut(list, object, module) else {
        unreachable!("a pause before takeoff");
    };
    let can_turn = pause.can_turn_in_place;
    let faced = update_face(list, object, module, can_turn);
    if find_waiter(list, ctx, object, module)? {
        return Ok(Step::Continue);
    }
    let now = ctx.frame;
    let id = list.objects[object].id;
    let takeoff_pause = jet_data(list, ctx, object, module).takeoff_pause;
    let AiStateId::PauseBeforeTakeoff(pause) = machine_state_mut(list, object, module) else {
        unreachable!("a pause before takeoff");
    };
    if !pause.reset_timer {
        pause.when_takeoff = now + takeoff_pause;
        if pause.waited_for_taxi == INVALID_ID {
            pause.waited_for_taxi = id;
            pause.when_transfer = now + 1;
        } else {
            // 2 seems odd, but is correct
            pause.when_transfer = now + 2;
        }
        pause.reset_timer = true;
    }
    let (when_takeoff, when_transfer) = (pause.when_takeoff, pause.when_transfer);
    // `friend_enableAfterburners(true)` once (`m_afterburners`, which the
    // condition being set already stands in for).
    let bit = crate::art::condition_bit("JETAFTERBURNER");
    if list.objects[object].module_conditions & bit == 0 {
        list.objects[object].module_conditions |= bit;
        afterburner_sound(list, ctx, object, true);
    }
    if now >= when_transfer {
        if let Some(pp) = get_pp(list, ctx, list.objects[object].producer) {
            transfer_runway_reservation(list, ctx, pp, id)?;
        }
    }
    if now >= when_takeoff && faced {
        return Ok(Step::Success);
    }
    Ok(Step::Continue)
}

/// `JetOrHeliParkOrientState::onEnter`: a helicopter need not.
fn enter_park_orient(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    if is_helipad_craft(list, ctx, object) {
        return Ok(Step::Success);
    }
    *machine_state_mut(list, object, module) = AiStateId::ParkOrient;
    let jet = jet_state_mut(list, object, module);
    jet.takeoff_in_progress = false;
    jet.landing_in_progress = true;
    let producer = list.objects[object].producer;
    ai_mut(list, object, module).ignore_obstacle = producer;
    Ok(Step::Continue)
}

/// `JetOrHeliParkOrientState::update`: put on its space by magic, it turns
/// to the space's orientation.
fn update_park_orient(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    if list.objects[object].effectively_dead {
        return Ok(Step::Failure);
    }
    let Some(pp) = get_pp(list, ctx, list.objects[object].producer) else {
        return Ok(Step::Failure);
    };
    let id = list.objects[object].id;
    let offset = jet_data(list, ctx, object, module).parking_offset;
    let Some(info) = reserve_space(list, ctx, pp, id, offset)? else {
        return Ok(Step::Failure);
    };
    let orientation = list.objects[object].orientation;
    if std_angle_diff(orientation, info.parking_orientation)?.abs() <= 0.001 {
        return Ok(Step::Success);
    }
    if let Some(p) = physics_module(list, ctx, object) {
        if let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state {
            scrub_velocity_2d(physics, 0.0);
        }
    }
    // A carrier's jet stands on its space's prep point, not the space moved
    // by its parking offset.
    let on_deck = list.objects[object].status & crate::death::status_bit("DECK_HEIGHT_OFFSET") != 0;
    let mut hover = if on_deck {
        info.runway_prep
    } else {
        info.parking_space
    };
    hover[2] = list.objects[object].position[2];
    set_position(list, ctx, object, hover)?;
    ai_mut(list, object, module).locomotor_goal =
        LocomotorGoalType::Angle(info.parking_orientation);
    Ok(Step::Continue)
}

/// `JetOrHeliReloadAmmoState::onEnter`: the time is that of the weapon
/// that would take longest to fill from what it has, at least a frame.
fn enter_reload(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let jet = jet_state_mut(list, object, module);
    jet.takeoff_in_progress = false;
    jet.landing_in_progress = false;
    jet.use_special_return_loco = false;
    let templates = current_weapons(list, ctx, object);
    let now = ctx.frame;
    let mut reload_time = 0;
    for (slot, template) in templates.iter().enumerate() {
        let Some(template) = template else {
            continue;
        };
        let bonus = compute_bonus(list, ctx, object, template)?;
        let Some(weapon) = list.objects[object].weapon_set.weapons[slot].as_mut() else {
            continue;
        };
        let remaining = weapon.remaining_ammo(now);
        let clip_size = template.clip_size;
        let mut time =
            (template.clip_reload_time as f32 / bonus[BONUS_RATE_OF_FIRE]).floor() as i32;
        if clip_size > 0 {
            time = (time * (clip_size - remaining)) / clip_size;
        }
        reload_time = reload_time.max(time.max(0) as u32);
    }
    let reload_time = reload_time.max(1);
    *machine_state_mut(list, object, module) = AiStateId::ReloadAmmo {
        reload_time,
        reload_done_frame: now + reload_time,
    };
    Ok(Step::Continue)
}

/// `JetOrHeliReloadAmmoState::update`, the retail way, whatever became of
/// the airfield: each weapon fills as the time goes, and it is done when
/// all are full.
fn update_reload(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Step> {
    let AiStateId::ReloadAmmo {
        reload_time,
        reload_done_frame,
    } = *machine_state_mut(list, object, module)
    else {
        unreachable!("a reload");
    };
    let templates = current_weapons(list, ctx, object);
    let now = ctx.frame;
    let mut all_done = true;
    for (slot, template) in templates.iter().enumerate() {
        let Some(template) = template else {
            continue;
        };
        let Some(weapon) = list.objects[object].weapon_set.weapons[slot].as_mut() else {
            continue;
        };
        let percent = if now >= reload_done_frame {
            1.0
        } else {
            (reload_time - (reload_done_frame - now)) as f32 / reload_time as f32
        };
        weapon.set_clip_percent_full(template, percent, false, now);
        if weapon.remaining_ammo(now) != template.clip_size {
            all_done = false;
        }
    }
    Ok(if all_done {
        Step::Success
    } else {
        Step::Continue
    })
}

/// `friend_enableAfterburners`'s sound, for the client: on, the template's
/// `Afterburner` per-unit sound starts unless it plays; off, it stops.
pub(crate) fn afterburner_sound(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    on: bool,
) {
    use crate::fx_events::{FxEvent, HeldSound};
    let o = &list.objects[object];
    let id = o.id;
    let event = if on {
        let Some(event) = ctx.things.templates[o.template]
            .per_unit_sounds
            .get(&b"Afterburner"[..])
            .filter(|e| !e.is_empty())
        else {
            return;
        };
        FxEvent::HeldSoundStart {
            holder: id,
            slot: HeldSound::Afterburner,
            event: event.clone(),
            object: id,
            unless_playing: true,
        }
    } else {
        FxEvent::HeldSoundStop {
            holder: id,
            slot: HeldSound::Afterburner,
        }
    };
    list.fx_events.push(event);
}
