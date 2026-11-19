// Based on EA's PropagandaTowerBehavior.cpp, WeaponSet.cpp and Object.cpp;
// see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PropagandaTowerBehavior`: propaganda towers (and the towers on
//! Overlords and Emperors) making their allies around them enthusiastic
//! and healing them.

use crate::body::{attempt_healing, max_health};
use crate::contain::{is_damage_weapon, relationship};
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{
    find_weapon_template_set, NewObjectContext, ObjectId, ObjectList,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::objects_in_range_of_position;
use crate::player::Relationship;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, template_mask};
use iron_dunes_data::module::PropagandaTowerBehaviorModuleData;
use std::io;

const OBJECT_STATUS_SOLD: u128 = 1 << 19;
const DISABLED_HELD: u32 = 1 << 3;
const WEAPONBONUSCONDITION_ENTHUSIASTIC: u32 = 1 << 8;
const WEAPONBONUSCONDITION_SUBLIMINAL: u32 = 1 << 15;

/// `PropagandaTowerBehavior`'s state: its last scan's frame and the
/// objects it found (`m_insideList`). `doScan` prepends each object the
/// iterator yields (the iterator is newest-first), so the list ends up in
/// discovery order, the order its removal loops walk it in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PropagandaTower {
    pub last_scan_frame: u32,
    pub inside: Vec<ObjectId>,
}

fn tower(list: &mut ObjectList, object: usize, module: usize) -> &mut PropagandaTower {
    let ModuleState::PropagandaTower(tower) = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a PropagandaTowerBehavior");
    };
    tower
}

/// `PropagandaTowerBehavior::update`: nothing under construction; a sold
/// tower removes its influence and sleeps forever, as does (keeping it)
/// one effectively dead. One disabled other than held, or riding in
/// something that rides in something, removes its influence. Otherwise,
/// once its delay has passed since its last scan, it scans
/// ([`do_scan`]); then each object it found that still exists and
/// counts for the score gets its effect ([`effect_logic`]), and the rest
/// leave its list.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PropagandaTowerBehaviorModuleData,
) -> io::Result<u32> {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if o.status & OBJECT_STATUS_SOLD != 0 {
        remove_all_influence(list, ctx, object, module, data)?;
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if o.effectively_dead {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if o.disabled_mask & !DISABLED_HELD != 0
        || o.contained_by
            .is_some_and(|c| list.objects[c].contained_by.is_some())
    {
        remove_all_influence(list, ctx, object, module, data)?;
        return Ok(UPDATE_SLEEP_NONE);
    }
    let now = ctx.frame;
    if now.wrapping_sub(tower(list, object, module).last_scan_frame) >= data.scan_delay {
        do_scan(list, ctx, object, module, data)?;
        tower(list, object, module).last_scan_frame = now;
    }
    let inside = std::mem::take(&mut tower(list, object, module).inside);
    let mut kept = Vec::with_capacity(inside.len());
    for id in inside {
        let Some(other) = list.find(id) else {
            continue;
        };
        let thing = &ctx.things.templates[list.objects[other].template];
        if [
            "SCORE",
            "SCORE_CREATE",
            "SCORE_DESTROY",
            "MP_COUNT_FOR_VICTORY",
        ]
        .iter()
        .any(|kind| is_kind_of(thing, kind))
        {
            effect_logic(list, ctx, object, other, true, data)?;
            kept.push(id);
        }
    }
    tower(list, object, module).inside = kept;
    Ok(UPDATE_SLEEP_NONE)
}

/// `PropagandaTowerBehavior::doScan`: a tower riding in something (an
/// Emperor, a vehicle that is not a portable structure, in a Helix)
/// does not scan. Otherwise its allies in range of its position (from
/// center, in 2D), alive, on or off the map as it is and not
/// structures, itself only if it affects itself, are the new list; those
/// on the old list but not the new lose its effect. Each scan plays its
/// pulse effect (`FXList::doFXObj`, the upgraded one once it has the
/// upgrade) for the client.
fn do_scan(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PropagandaTowerBehaviorModuleData,
) -> io::Result<()> {
    let o = &list.objects[object];
    if let Some(overlord) = o.contained_by {
        let thing = &ctx.things.templates[o.template];
        if kind_of!(thing, "VEHICLE") && !kind_of!(thing, "PORTABLE_STRUCTURE") {
            return Ok(());
        }
        if list.objects[overlord].contained_by.is_some() {
            return Ok(());
        }
    }
    // "The act of scanning is when we play our effect": the upgraded
    // pulse once the player (or, for an object upgrade, the tower) has the
    // upgrade. Whether a stealthed tower or Overlord hides it from the
    // local player is the client's.
    let upgraded = ctx
        .upgrades
        .find(&data.upgrade_required, ctx.name_keys)
        .is_some_and(|u| {
            let mask = template_mask(u);
            if u.upgrade_type == iron_dunes_data::upgrade::UPGRADE_TYPE_OBJECT {
                list.objects[object].upgrades_completed & mask != 0
            } else {
                let player = controlling_player(list, ctx, object);
                ctx.players.players[player].upgrades_completed & mask != 0
            }
        });
    let pulse = if upgraded {
        data.upgraded_pulse_fx
    } else {
        data.pulse_fx
    };
    crate::fx_events::record_fx_obj(
        list,
        ctx,
        pulse,
        crate::fx_events::FxCause::PropagandaPulse,
        object,
        0,
    );
    let o = &list.objects[object];
    let ctx_ref: &NewObjectContext<'_> = ctx;
    let found = objects_in_range_of_position(list, o.position, data.scan_radius, |other| {
        let them = &list.objects[other];
        Ok(
            relationship(list, ctx_ref, object, other) == Relationship::Allies
                && !them.effectively_dead
                && them.off_map == o.off_map
                && !kind_of!(&ctx_ref.things.templates[them.template], "STRUCTURE"),
        )
    })?;
    let mut new_inside: Vec<ObjectId> = found
        .into_iter()
        .filter(|&other| other != object || data.affects_self)
        .map(|other| list.objects[other].id)
        .collect();
    // The iterator is discovery order reversed; the original prepends each
    // object it yields, which reverses that back to discovery order.
    new_inside.reverse();
    let old_inside = std::mem::take(&mut tower(list, object, module).inside);
    for id in old_inside {
        if !new_inside.contains(&id) {
            if let Some(other) = list.find(id) {
                effect_logic(list, ctx, object, other, false, data)?;
            }
        }
    }
    tower(list, object, module).inside = new_inside;
    Ok(())
}

/// `PropagandaTowerBehavior::removeAllInfluence`: every object on its
/// list loses its effect, and the list empties.
fn remove_all_influence(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PropagandaTowerBehaviorModuleData,
) -> io::Result<()> {
    let inside = std::mem::take(&mut tower(list, object, module).inside);
    for id in inside {
        if let Some(other) = list.find(id) {
            effect_logic(list, ctx, object, other, false, data)?;
        }
    }
    Ok(())
}

/// `PropagandaTowerBehavior::onCapture`: none for the neutral player.
pub(crate) fn on_capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PropagandaTowerBehaviorModuleData,
    new_owner: usize,
) -> io::Result<()> {
    if new_owner == 0 {
        remove_all_influence(list, ctx, object, module, data)?;
        crate::body::wake_module(
            list,
            ctx,
            object,
            module,
            crate::update::UPDATE_SLEEP_FOREVER,
        );
    } else {
        crate::body::wake_module(list, ctx, object, module, crate::update::UPDATE_SLEEP_NONE);
    }
    Ok(())
}

/// `PropagandaTowerBehavior::onDie` and `onDelete`.
pub(crate) fn on_die_or_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PropagandaTowerBehaviorModuleData,
) -> io::Result<()> {
    remove_all_influence(list, ctx, object, module, data)
}

/// `PropagandaTowerBehavior::effectLogic`: giving, an object with a
/// damage weapon becomes enthusiastic (and subliminal once the tower's
/// player has its upgrade), and one with a body is healed its share of
/// a second's heal percent of its maximum health, from the tower as its
/// sole benefactor ([`attempt_healing_from_sole_benefactor`]). Taking
/// it away clears both bonuses. The weapons' reload times would follow
/// a changed bonus, but no weapon has fired, so none is reloading. (Its
/// upgrade is looked up as the object is made; one not found would
/// crash.)
fn effect_logic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
    giving: bool,
    data: &PropagandaTowerBehaviorModuleData,
) -> io::Result<()> {
    let Some(upgrade) = ctx.upgrades.find(&data.upgrade_required, ctx.name_keys) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a propaganda tower without its upgrade",
        ));
    };
    let mask = template_mask(upgrade);
    let player = controlling_player(list, ctx, object);
    let upgraded = ctx.players.players[player].upgrades_completed & mask != 0;
    if !giving {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            other,
            WEAPONBONUSCONDITION_ENTHUSIASTIC,
            false,
        )?;
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            other,
            WEAPONBONUSCONDITION_SUBLIMINAL,
            false,
        )?;
        return Ok(());
    }
    if has_any_damage_weapon(list, ctx, other) {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            other,
            WEAPONBONUSCONDITION_ENTHUSIASTIC,
            true,
        )?;
        if upgraded {
            crate::weapon::set_weapon_bonus_condition(
                list,
                ctx,
                other,
                WEAPONBONUSCONDITION_SUBLIMINAL,
                true,
            )?;
        }
    }
    if list.objects[other].body.is_some() {
        let percent = if upgraded {
            data.upgraded_auto_heal_percent_per_second
        } else {
            data.auto_heal_percent_per_second
        };
        // `percent / LOGICFRAMES_PER_SECOND * max` in the source; retail
        // multiplies the maximum by the percent, then by the rounded
        // reciprocal `1.0f/30` (0x66c73a-0x66c749).
        let amount = max_health(&list.objects[other]) * percent * (1.0 / 30.0);
        attempt_healing_from_sole_benefactor(list, ctx, other, amount, object, data.scan_delay)?;
    }
    Ok(())
}

/// `Object::hasAnyDamageWeapon` (`WeaponSet::m_hasDamageWeapon`): a
/// weapon of the current weapon set does damage.
fn has_any_damage_weapon(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let Some(set) = find_weapon_template_set(thing, o.weapon_set_flags) else {
        return false;
    };
    thing.weapon_sets[set]
        .weapons
        .iter()
        .flatten()
        .filter_map(|&key| ctx.weapons.get(key))
        .any(is_damage_weapon)
}

/// `Object::attemptHealingFromSoleBenefactor`, the healing that does not
/// stack: once the last benefactor's time is up (after its frame), or
/// from the same one, the source becomes its benefactor for `duration`
/// frames and heals it ([`attempt_healing`]). False when someone else is
/// still the benefactor, so the caller's healing was rejected.
pub(crate) fn attempt_healing_from_sole_benefactor(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    amount: f32,
    source: usize,
    duration: u32,
) -> io::Result<bool> {
    let now = ctx.frame;
    let id = list.objects[source].id;
    let o = &mut list.objects[object];
    if now > o.sole_healing_benefactor_expiration_frame || o.sole_healing_benefactor == id {
        o.sole_healing_benefactor = id;
        o.sole_healing_benefactor_expiration_frame = now.wrapping_add(duration);
        attempt_healing(list, ctx, object, amount, Some(source))?;
        return Ok(true);
    }
    Ok(false)
}
