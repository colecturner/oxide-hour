//! `FlightDeckBehavior` (FlightDeckBehavior.cpp), an aircraft carrier's
//! AI module: its first update parks its jets on the deck's spaces, and
//! every update keeps its spaces free of the dead, moves idle jets up to
//! empty front spaces, replaces lost jets and launches them on orders.
//! Its own AI is a stump: the base AI update never runs.

use crate::ai::{ai, ai_mut, OBJECT_STATUS_AIRBORNE_TARGET};
use crate::module::{FlightDeck, FlightDeckSpace};
use crate::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::parking_place::bone_position_and_angle;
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

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

fn deck(list: &mut ObjectList, object: usize, module: usize) -> &mut FlightDeck {
    ai_mut(list, object, module)
        .flight_deck
        .as_mut()
        .expect("a flight deck's state")
}

/// `FlightDeckBehavior::buildInfo`, making its jets: none while the
/// carrier is under construction or sold. Its spaces go by row, then
/// runway (runway 1 space 1, runway 2 space 1, runway 1 space 2...),
/// each at its runway's space bone of that row (the original's loop
/// stops at the row whatever the bones listed, so a runway with fewer
/// spaces is not ported), with the bone's angle. For each space, if the
/// payload's template exists, a jet joins the controlling player's
/// default team, produced by the carrier, with its deck height status,
/// placed and turned to the space, and the space is its. The runways'
/// bones (for takeoff, landing, taxiing and creation) are only read by
/// launches, landings and replacements.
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
            let Some(bone) = data.runway_info[col].spaces_bone_names.get(row) else {
                return Err(unsupported(
                    "a flight deck runway with fewer spaces than its rows is not ported",
                ));
            };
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
    let deck = deck(list, object, module);
    deck.spaces = spaces;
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

/// `FlightDeckBehavior::isAbleToGiveUpParkingSpace`: a missing or
/// airborne jet can; an idle one cannot. A busy jet on the deck (taxiing
/// to its space, landing, or waiting to take off) is not ported.
fn is_able_to_give_up_parking_space(list: &ObjectList, jet: Option<usize>) -> io::Result<bool> {
    let Some(jet) = jet else {
        return Ok(true);
    };
    if list.objects[jet].status & OBJECT_STATUS_AIRBORNE_TARGET != 0 {
        return Ok(true);
    }
    match ai_module(list, jet) {
        Some(m) if !ai(list, jet, m).is_idle() => {
            Err(unsupported("a busy jet on a flight deck is not ported"))
        }
        _ => Ok(false),
    }
}

/// `FlightDeckBehavior::isAbleToMoveForward`: an idle jet on the deck. A
/// busy one, which may be reloading, is not ported.
fn is_able_to_move_forward(list: &ObjectList, jet: usize) -> io::Result<bool> {
    let Some(m) = ai_module(list, jet) else {
        return Ok(false);
    };
    if list.objects[jet].status & OBJECT_STATUS_AIRBORNE_TARGET != 0 {
        return Ok(false);
    }
    if ai(list, jet, m).is_idle() {
        return Ok(true);
    }
    Err(unsupported(
        "a busy jet moving up a flight deck is not ported",
    ))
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

/// `FlightDeckBehavior::update`, every frame: the spaces are built
/// ([`build_info`]) and their dead jets purged (`purgeDead`; no runway
/// is reserved yet, so their list stays empty), and those due a heal
/// healed. Each cleanup period, a space whose
/// jet is gone or can give it up takes the first jet of its runway
/// behind it that can move forward (`isAbleToMoveForward`), which taxis
/// there; moving a jet up is not ported. A carrier with an empty space
/// and a production queue, not producing and past its delay, would queue
/// a replacement, which is not ported. With no jet it may not attack.
/// No order to take off has been given (only a player's or script's
/// command designates one), so no wave is launched and no ramp raised;
/// the catapult's steam is a particle effect.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FlightDeckBehaviorModuleData,
) -> io::Result<u32> {
    build_info(list, ctx, object, module, data)?;
    let mut spaces = deck(list, object, module).spaces.clone();
    for space in &mut spaces {
        if space.object_in_space != INVALID_ID && live(list, space.object_in_space).is_none() {
            space.object_in_space = INVALID_ID;
        }
    }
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
        let amount = HEAL_RATE_FRAMES as f32 * data.heal_amount * (1.0 / 30.0);
        for id in deck(list, object, module).healing.clone() {
            if let Some(jet) = live(list, id) {
                crate::body::attempt_healing(list, ctx, jet, amount, Some(object))?;
            }
        }
    }
    if now >= deck(list, object, module).next_cleanup_frame {
        deck(list, object, module).next_cleanup_frame = now + data.cleanup_frames;
        let cols = data.num_cols.max(0) as usize;
        // No runway completes a move up (which is not ported), so none is
        // skipped for having done so.
        for i in 0..spaces.len() {
            let jet = live(list, spaces[i].object_in_space);
            if !is_able_to_give_up_parking_space(list, jet)? {
                continue;
            }
            if let Some(behind) = spaces.get(i + cols) {
                if let Some(parked) = live(list, behind.object_in_space) {
                    if is_able_to_move_forward(list, parked)? {
                        return Err(unsupported("a jet moving up a flight deck is not ported"));
                    }
                }
            }
        }
    }
    if deck(list, object, module).next_allowed_production_frame <= now {
        deck(list, object, module).started_production_frame = crate::update::UPDATE_SLEEP_FOREVER;
    }
    if spaces.iter().any(|s| s.object_in_space == INVALID_ID) {
        let production = list.objects[object]
            .modules
            .iter()
            .enumerate()
            .any(|(m, _)| {
                matches!(
                    crate::upgrade::module_data(list, ctx, object, m),
                    Some(ModuleData::ProductionUpdate(_))
                )
            });
        let d = deck(list, object, module);
        if production && now >= d.next_allowed_production_frame && d.has_payload {
            return Err(unsupported("a flight deck's replacement jet is not ported"));
        }
    }
    let has_aircraft = spaces.iter().any(|s| s.object_in_space != INVALID_ID);
    let o = &mut list.objects[object];
    if has_aircraft {
        o.status &= !OBJECT_STATUS_NO_ATTACK;
    } else {
        o.status |= OBJECT_STATUS_NO_ATTACK;
    }
    for space in spaces.iter().take(data.num_cols.max(0) as usize) {
        let jet = live(list, space.object_in_space);
        if jet.is_some() {
            is_able_to_give_up_parking_space(list, jet)?;
        }
    }
    deck(list, object, module).spaces = spaces;
    Ok(UPDATE_SLEEP_NONE)
}
