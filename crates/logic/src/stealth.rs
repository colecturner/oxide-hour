//! `StealthUpdate`: an object that stealths once allowed and its delay
//! has passed, and is revealed while detected.

use crate::ai::group::rider_list;
use crate::contain::{contain_module_data, is_passenger_allowed_to_fire, relationship};
use crate::game_logic::is_kind_of;
use crate::module::{CommandSource, ModuleState};
use crate::object::{NewObjectContext, ObjectId, ObjectList};
use crate::partition::is_garrisonable;
use crate::pathfind::ai_module;
use crate::physics::physics_module;
use crate::player::Relationship;
use crate::properties::{FOREVER, OBJECT_STATUS_SCRIPT_UNSTEALTHED};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::module::{
    ModuleData, StealthDetectorUpdateModuleData, StealthUpdateModuleData,
};
use std::io;

/// `OBJECT_STATUS_UNDER_CONSTRUCTION`, `IS_FIRING_WEAPON`, `STEALTHED`,
/// `DETECTED`, `CAN_STEALTH`, `SOLD` and `IS_USING_ABILITY`.
const OBJECT_STATUS_UNDER_CONSTRUCTION: u128 = 1 << 3;
const OBJECT_STATUS_IS_FIRING_WEAPON: u128 = 1 << 14;
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;
const OBJECT_STATUS_CAN_STEALTH: u128 = 1 << 18;
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
/// `OBJECT_STATUS_IS_ATTACKING`.
const OBJECT_STATUS_IS_ATTACKING: u128 = 1 << 23;
const OBJECT_STATUS_IS_USING_ABILITY: u128 = 1 << 24;

/// The `STEALTH_NOT_WHILE_*` and `STEALTH_ONLY_WITH_BLACK_MARKET` levels.
const STEALTH_NOT_WHILE_ATTACKING: u32 = 0x01;
const STEALTH_NOT_WHILE_MOVING: u32 = 0x02;
const STEALTH_NOT_WHILE_USING_ABILITY: u32 = 0x04;
const STEALTH_NOT_WHILE_FIRING_PRIMARY: u32 = 0x08;
const STEALTH_NOT_WHILE_FIRING_WEAPON: u32 = 0x08 | 0x10 | 0x20;
const STEALTH_ONLY_WITH_BLACK_MARKET: u32 = 0x40;
const STEALTH_NOT_WHILE_TAKING_DAMAGE: u32 = 0x80;
const STEALTH_NOT_WHILE_RIDERS_ATTACKING: u32 = 0x100;

/// `INVALID_VEL_MAG`.
const INVALID_VEL_MAG: f32 = -1.0;

/// `Object::setStatus` / `clearStatus` of the stealth bits (`STEALTHED`,
/// `DETECTED`, `DISGUISED`, with `CAN_STEALTH` alongside): when the status
/// changes, an object that reveals itself to all (`ShroudRevealToAllRange`)
/// redoes its partition looks (`handlePartitionCellMaintenance`), which
/// queues the unlook of its old look and looks again. The construction
/// branch of `setStatus` cannot fire for these bits.
fn set_stealth_status(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    object_status: u128,
    set: bool,
) {
    let o = &mut list.objects[object];
    let old = o.status;
    if set {
        o.status |= object_status;
    } else {
        o.status &= !object_status;
    }
    if o.status != old && ctx.things.templates[o.template].shroud_reveal_to_all_range > 0.0 {
        crate::partition::handle_partition_cell_maintenance(list, ctx, object);
    }
}

/// `StealthUpdate::receiveGrant`, on the object's stealth if it can take
/// it: on, it may stealth at once for the frames; off, it cannot. What can
/// disguise does not take it. A bike then forwards the same grant to its
/// rider's stealth, if it has one.
pub fn receive_grant(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    active: bool,
    frames: u32,
) -> io::Result<()> {
    let Some(ModuleData::StealthUpdate(d)) = module_data(list, ctx, object, module) else {
        unreachable!("a stealth module");
    };
    if d.team_disguised {
        return Ok(());
    }
    let now = ctx.frame;
    set_stealth_status(
        list,
        ctx,
        object,
        status_bit!("CAN_STEALTH") | OBJECT_STATUS_STEALTHED,
        active,
    );
    let o = &mut list.objects[object];
    let ModuleState::Stealth {
        enabled,
        stealth_allowed_frame,
        frames_granted,
        ..
    } = &mut o.modules[module].state
    else {
        unreachable!("a stealth module");
    };
    *enabled = active;
    if active {
        *stealth_allowed_frame = now;
        *frames_granted = frames;
        crate::body::wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
    } else {
        *stealth_allowed_frame = FOREVER;
        *frames_granted = 0;
    }
    // `RiderChangeContain::friend_getRider`, the first rider in the bike's
    // list, takes the same grant through its own `StealthUpdate`.
    if matches!(
        contain_module_data(list, ctx, object),
        Some(ModuleData::RiderChangeContain(_))
    ) {
        let rider = rider_list(list, ctx, object).first().copied();
        if let Some(rider) = rider {
            if let Some((rider_module, _)) = stealth_of(list, ctx, rider) {
                receive_grant(list, ctx, rider, rider_module, active, frames)?;
            }
        }
    }
    Ok(())
}

/// `SupplyCenterDockUpdate::action`'s grant to a docker of a stealthed
/// center: its stealth takes the grant if temporary already, or if it could
/// not stealth otherwise. (Without stealth the original only complains.)
pub(crate) fn grant_temporary_stealth(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    docker: usize,
    frames: u32,
) -> io::Result<()> {
    let Some((module, _)) = stealth_of(list, ctx, docker) else {
        return Ok(());
    };
    let ModuleState::Stealth { frames_granted, .. } = list.objects[docker].modules[module].state
    else {
        unreachable!("a stealth module");
    };
    if frames_granted > 0 || list.objects[docker].status & status_bit!("CAN_STEALTH") == 0 {
        receive_grant(list, ctx, docker, module, true, frames)?;
    }
    Ok(())
}

/// `StealthUpdate::update`, for an object with no saved disguise to
/// restore and no victim (none attacks yet): a
/// disabled one sleeps forever. Temporary stealth counts down, and ends at
/// once when its player commands the unit. Its own rules apply
/// (or, with `UseRiderStealth`, its first rider's, [`stealth_owner`]; a
/// rider without a `StealthUpdate` leaves the original's delay unset, so
/// the object's own delay is taken);
/// allowed, it stealths once its
/// allowed frame comes, otherwise it waits its delay from now and
/// unstealths. It is detected until its detection expires (a spawner
/// whose slaves cannot all stealth marks them). The drawable's opacity, pulse phase and stealth look,
/// the sounds and the hint are the client's. It runs every frame while
/// enabled.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &StealthUpdateModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    let ModuleState::Stealth { enabled, .. } = list.objects[object].modules[module].state else {
        unreachable!("a stealth module");
    };
    if !enabled {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if update_disguise_transition(list, ctx, object, module, data)? {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if data.reveal_distance_from_target > 0.0 {
        let victim = ai_module(list, object)
            .and_then(|ai| list.find(crate::ai::ai(list, object, ai).current_victim));
        if let Some(victim) = victim {
            let reveal = data.reveal_distance_from_target;
            if crate::partition::center_distance_sqr_2d(list, object, victim) <= reveal * reveal {
                mark_as_detected(list, ctx, object, module, data, 0)?;
                return Ok(UPDATE_SLEEP_NONE);
            }
        }
    }
    let owner = stealth_owner(list, ctx, object, data)?;
    // The original leaves its delay unset when the stealth owner is a rider
    // without a `StealthUpdate`; the object's own delay is taken there.
    let mut stealth_delay = data.stealth_delay;
    if owner != object {
        if let Some((_, rider)) = stealth_of(list, ctx, owner) {
            stealth_delay = rider.stealth_delay;
        }
    }
    if let ModuleState::Stealth { frames_granted, .. } =
        &mut list.objects[object].modules[module].state
    {
        if *frames_granted > 0 {
            *frames_granted -= 1;
            let left = *frames_granted;
            let commanded = ai_module(list, object).is_some_and(|ai| {
                crate::ai::ai(list, object, ai).last_command_source == CommandSource::Player
            });
            if commanded || left == 0 {
                receive_grant(list, ctx, object, module, false, 0)?;
            }
        }
    }
    let allowed = allowed_to_stealth(list, ctx, object, module, data, owner)?;
    let ModuleState::Stealth {
        stealth_allowed_frame,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a stealth module");
    };
    if allowed {
        if *stealth_allowed_frame > now {
            return Ok(UPDATE_SLEEP_NONE);
        }
    } else {
        *stealth_allowed_frame = now.wrapping_add(stealth_delay);
    }
    // Stealthing, or unstealthing of its own will, plays `SoundStealthOn`
    // for all to hear.
    let id = list.objects[object].id;
    let was_stealthed = list.objects[object].status & OBJECT_STATUS_STEALTHED != 0;
    if allowed != was_stealthed {
        let thing = &ctx.things.templates[list.objects[object].template];
        list.fx_events.object_sound(thing, "SoundStealthOn", id);
    }
    set_stealth_status(list, ctx, object, OBJECT_STATUS_STEALTHED, allowed);
    let ModuleState::Stealth {
        detection_expires_frame,
        ..
    } = list.objects[object].modules[module].state
    else {
        unreachable!("a stealth module");
    };
    let detected = detection_expires_frame > now;
    let was_detected = list.objects[object].status & OBJECT_STATUS_DETECTED != 0;
    // First detected, `SoundStealthOff`; no longer detected,
    // `SoundStealthOn`, but only for a local player controlling it.
    if detected && !was_detected {
        let thing = &ctx.things.templates[list.objects[object].template];
        list.fx_events.object_sound(thing, "SoundStealthOff", id);
    } else if !detected && was_detected {
        let thing = &ctx.things.templates[list.objects[object].template];
        if let Some(event) = crate::fx_events::template_sound(thing, "SoundStealthOn") {
            let controller = controlling_player(list, ctx, object);
            list.fx_events
                .push(crate::fx_events::FxEvent::ControlledSound {
                    event: event.to_vec(),
                    object: id,
                    controller,
                });
        }
    }
    set_stealth_status(list, ctx, object, OBJECT_STATUS_DETECTED, detected);
    let contained_by = list.objects[object].contained_by;
    if detected != was_detected {
        if let Some(container) = contained_by {
            if is_garrisonable(list, ctx, container) {
                recalc_apparent_controlling_player(list, ctx, container)?;
            }
        }
    }
    // `calcSleepTime`: a temporary grant cancelled during this update
    // (a player order, or the last granted frame) turns the module off
    // now, so this update must sleep forever rather than wake next frame.
    let enabled = matches!(
        list.objects[object].modules[module].state,
        ModuleState::Stealth { enabled: true, .. }
    );
    Ok(if enabled {
        UPDATE_SLEEP_NONE
    } else {
        UPDATE_SLEEP_FOREVER
    })
}

/// `GarrisonContain::recalcApparentControllingPlayer` for a container a
/// stealth owner has just been detected in or cleared in: remember its team
/// the first time, join the first rider's player while anyone is inside,
/// and go back to the remembered team once empty. Other garrisonable
/// containers (an overlord redirecting to a garrison) inherit the base
/// `OpenContain` no-op.
fn recalc_apparent_controlling_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    let Some(module) = list.objects[container]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
    else {
        return Ok(());
    };
    let (original, rider) = {
        let own_team = list.objects[container].team;
        let ModuleState::Garrison(state) = &mut list.objects[container].modules[module].state
        else {
            unreachable!("a GarrisonContain module");
        };
        (
            *state.original_team.get_or_insert(own_team),
            state.contain.contained.first().copied(),
        )
    };
    let team = match rider {
        Some(rider) => {
            let player = controlling_player(list, ctx, rider);
            ctx.players.players[player].default_team
        }
        None => Some(original),
    };
    if let Some(team) = team {
        crate::capture::set_team(list, ctx, container, team)?;
    }
    Ok(())
}

/// `StealthUpdate::calcStealthOwner`: with `UseRiderStealth`, the first
/// rider in the container's `getContainedItemsList`, whose rules and delay
/// decide whether the container stealths (its effects stay the container's);
/// otherwise, or with no rider, the object itself.
fn stealth_owner(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    data: &StealthUpdateModuleData,
) -> io::Result<usize> {
    if !data.use_rider_stealth || contain_module_data(list, ctx, object).is_none() {
        return Ok(object);
    }
    Ok(rider_list(list, ctx, object)
        .first()
        .copied()
        .unwrap_or(object))
}

/// `Object::getStealth`: the object's `StealthUpdate` module and data. The
/// constructor sets `m_stealth` for each behavior module that has one, in
/// module order, and only a debug assertion objects to a second
/// (`Object.cpp:430-435`), so an object with two (the Stealth General's
/// rebels) answers with its last. Each module still updates on its own and
/// sets or clears `DETECTED` from its own expiry, so detecting the first
/// one would be undone by the second in the same frame.
pub(crate) fn stealth_of<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<(usize, &'a StealthUpdateModuleData)> {
    let module = stealth_module(list, ctx, object)?;
    match module_data(list, ctx, object, module) {
        Some(ModuleData::StealthUpdate(d)) => Some((module, d)),
        _ => None,
    }
}

/// The module index of `Object::getStealth` ([`stealth_of`]): the last
/// `StealthUpdate` module.
pub(crate) fn stealth_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    (0..list.objects[object].modules.len()).rev().find(|&m| {
        matches!(
            module_data(list, ctx, object, m),
            Some(ModuleData::StealthUpdate(_))
        )
    })
}

/// `SpawnBehavior::areAllSlavesStealthed`: each living slave, in order
/// until one is not, has a stealth module that allows it to stealth.
fn are_all_slaves_stealthed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    slaves: &[ObjectId],
) -> io::Result<bool> {
    for &id in slaves {
        let Some(slave) = list.find(id) else {
            continue;
        };
        let Some((module, data)) = stealth_of(list, ctx, slave) else {
            return Ok(false);
        };
        if !allowed_to_stealth(list, ctx, slave, module, data, slave)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `SpawnBehavior::revealSlaves`: `StealthUpdate::markAsDetected` of
/// each living slave with a stealth module, for the stealth owner's delay
/// from now and with its disguise coming off.
fn reveal_slaves(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    slaves: &[ObjectId],
) -> io::Result<()> {
    for &id in slaves {
        let Some(slave) = list.find(id) else {
            continue;
        };
        let Some((module, data)) = stealth_of(list, ctx, slave) else {
            continue;
        };
        mark_as_detected(list, ctx, slave, module, data, 0)?;
    }
    Ok(())
}

/// `markAsDetected`'s order to idle enemies: every object with an AI of
/// each player that is the revealed object's enemy, within its vision
/// range of it, `wakeUpAndAttemptToTarget`s: an idle one checks its mood
/// now, randomly offset.
fn wake_enemies_in_range(list: &mut ObjectList, ctx: &NewObjectContext<'_>, victim: usize) {
    let owner = controlling_player(list, ctx, victim);
    let at = list.objects[victim].position;
    let now = ctx.frame;
    // Each player's relationship to the owner, looked up once: nothing
    // below changes one.
    let enemy_of_owner: Vec<bool> = ctx
        .players
        .players
        .iter()
        .map(|p| p.relations.get(&owner) == Some(&Relationship::Enemies))
        .collect();
    // [`ObjectList::slots`], read in place rather than collected: the walk
    // changes only the objects' AI states, not which slots are in use.
    let len = list.objects.len();
    let known = list.slots_known.min(len);
    let slots = list
        .slots_in_use
        .iter()
        .copied()
        .take_while(|&slot| slot < known)
        .chain(known..len);
    for i in slots {
        if !list.is_live(i) {
            continue;
        }
        // The tests are pure, so the cheap ones go first: an AI and the
        // range, then the controlling player's relationship.
        let Some(ai) = ai_module(list, i) else {
            continue;
        };
        let o = &list.objects[i];
        let d = [
            o.position[0] - at[0],
            o.position[1] - at[1],
            o.position[2] - at[2],
        ];
        // `srcpos.length()` as retail inlines it (VA 0x6b4e48-0x6b4e58):
        // `z*z + y*y`, then `x*x`.
        if ((d[2] * d[2] + d[1] * d[1]) + d[0] * d[0]).sqrt() > o.vision_range {
            continue;
        }
        let player = controlling_player(list, ctx, i);
        if !enemy_of_owner[player] {
            continue;
        }
        let ModuleState::Ai(ai) = &mut list.objects[i].modules[ai].state else {
            unreachable!("an AI module");
        };
        if !ai.is_idle() {
            continue;
        }
        ai.next_mood_check_time = now;
        ai.randomly_offset_mood_check = true;
    }
}

/// `OpenContain::isAnyRiderAttacking`: whether a rider in the container's
/// `getContainedItemsList` has `OBJECT_STATUS_IS_ATTACKING`.
fn any_rider_attacking(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    rider_list(list, ctx, object)
        .iter()
        .any(|&rider| list.objects[rider].status & OBJECT_STATUS_IS_ATTACKING != 0)
}

/// `StealthUpdate::allowedToStealth`: the stealth owner's stealth level
/// (a rider's, if it has a stealth module) and its `CAN_STEALTH`
/// status decide, the rest are the object's own. The black market check, when due, draws a delay from the logic
/// random stream before looking for a living, finished, unsold black
/// market of the controlling player. Damage taken in the last frame or
/// two, other than healing, prevents stealth; the timestamp starts at
/// `0xffff_ffff` so that first frame is ignored. None has fired yet, so the
/// firing rules apply only as the status does.
fn allowed_to_stealth(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &StealthUpdateModuleData,
    owner: usize,
) -> io::Result<bool> {
    let now = ctx.frame;
    let mut flags = data.stealth_level;
    if owner != object {
        if let Some((_, rider)) = stealth_of(list, ctx, owner) {
            flags = rider.stealth_level;
        }
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    // Slaves that are the weapons stealth all together or not at all.
    if kind_of!(thing, "SPAWNS_ARE_THE_WEAPONS") {
        let slaves = o.modules.iter().find_map(|m| match &m.state {
            ModuleState::Spawn(s) => Some(s.spawn_ids.clone()),
            _ => None,
        });
        if let Some(slaves) = slaves {
            if !are_all_slaves_stealthed(list, ctx, &slaves)? {
                reveal_slaves(list, ctx, &slaves)?;
                return Ok(false);
            }
        }
    }
    let o = &list.objects[object];
    let status = o.status;
    if flags & STEALTH_NOT_WHILE_ATTACKING != 0 && status & OBJECT_STATUS_IS_FIRING_WEAPON != 0 {
        return Ok(false);
    }
    if flags & STEALTH_NOT_WHILE_USING_ABILITY != 0 && status & OBJECT_STATUS_IS_USING_ABILITY != 0
    {
        return Ok(false);
    }
    let ModuleState::Stealth {
        next_black_market_check_frame,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a stealth module");
    };
    if flags & STEALTH_ONLY_WITH_BLACK_MARKET != 0 && *next_black_market_check_frame < now {
        let delay = data.black_market_check_frames as i32 + ctx.random.inclusive_i32(0, 10);
        *next_black_market_check_frame = next_black_market_check_frame.wrapping_add(delay as u32);
        let player = controlling_player(list, ctx, object);
        let black_market = list.slots().any(|i| {
            let other = &list.objects[i];
            kind_of!(&ctx.things.templates[other.template], "FS_BLACK_MARKET")
                && list.is_live(i)
                && !other.effectively_dead
                && other.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) == 0
                && controlling_player(list, ctx, i) == player
        });
        if !black_market {
            return Ok(false);
        }
    }
    let o = &list.objects[object];
    if list.objects[owner].status & OBJECT_STATUS_CAN_STEALTH == 0 {
        return Ok(false);
    }
    // Just damaged: no stealth while the last damage is a frame old or
    // newer, unless it healed. The timestamp starts at `0xffff_ffff`.
    if flags & STEALTH_NOT_WHILE_TAKING_DAMAGE != 0 {
        if let Some(body) = crate::body::active_body_data(o) {
            if body.last_damage_timestamp >= now.wrapping_sub(1)
                && body.last_damage_timestamp != 0xffff_ffff
                && DAMAGE_TYPE_NAMES[body.last_damage_type] != "HEALING"
            {
                return Ok(false);
            }
        }
    }
    if data.required_status != 0 && status & data.required_status != data.required_status {
        return Ok(false);
    }
    if status & data.forbidden_status != 0 {
        return Ok(false);
    }
    if flags & STEALTH_NOT_WHILE_FIRING_WEAPON != 0 && status & OBJECT_STATUS_IS_FIRING_WEAPON != 0
    {
        if flags & STEALTH_NOT_WHILE_FIRING_WEAPON == STEALTH_NOT_WHILE_FIRING_WEAPON {
            return Ok(false);
        }
        // Only those weapons, firing since last frame.
        let last_frame = now.wrapping_sub(1);
        for (slot, flag) in [STEALTH_NOT_WHILE_FIRING_PRIMARY, 0x10, 0x20]
            .iter()
            .enumerate()
        {
            if flags & flag != 0
                && list.objects[owner].weapon_set.weapons[slot]
                    .as_ref()
                    .is_some_and(|w| w.last_fire_frame >= last_frame)
            {
                return Ok(false);
            }
        }
    }
    if o.contained_by
        .is_some_and(|c| !is_garrisonable(list, ctx, c))
    {
        return Ok(false);
    }
    // isAnyRiderAttacking, for a container whose passengers may fire.
    if flags & STEALTH_NOT_WHILE_RIDERS_ATTACKING != 0
        && contain_module_data(list, ctx, object).is_some()
        && is_passenger_allowed_to_fire(list, ctx, object, None)?
        && any_rider_attacking(list, ctx, object)
    {
        return Ok(false);
    }
    if flags & STEALTH_NOT_WHILE_MOVING != 0 {
        if let Some(p) = physics_module(list, ctx, object) {
            let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state else {
                unreachable!("a physics module");
            };
            // getVelocityMagnitude caches the magnitude.
            if physics.vel_mag == INVALID_VEL_MAG {
                let [x, y, z] = physics.vel;
                physics.vel_mag = crate::physics::vel_magnitude_of([x, y, z]);
            }
            if physics.vel_mag > data.stealth_speed {
                return Ok(false);
            }
        }
    }
    let o = &list.objects[object];
    if o.script_status & OBJECT_STATUS_SCRIPT_UNSTEALTHED != 0 {
        return Ok(false);
    }
    Ok(true)
}

/// `StealthDetectorUpdate::update`. Dead or sold, it sleeps forever;
/// being built, it waits a frame; contained where it may not detect, it
/// sleeps its rate. Otherwise it looks at everything within its
/// detection range (its vision range without one), center to center
/// across the ground, that is stealthed or a garrison holding stealthy
/// units, an enemy or neutral, of its extra kinds and on the map exactly
/// when it is. A living one with stealth is detected until just after the
/// next look; otherwise, the garrison's riders with stealth, of other
/// players and not allies, a frame longer. Its pings, particle effects and
/// feedback are the client's, its ping a client-only event. It sleeps its
/// rate.
pub(crate) fn update_detector(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    data: &StealthDetectorUpdateModuleData,
) -> io::Result<u32> {
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if o.status & OBJECT_STATUS_SOLD != 0 {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if let Some(container) = o.contained_by {
        let allowed = if is_garrisonable(list, ctx, container) {
            data.can_detect_while_garrisoned
        } else {
            data.can_detect_while_transported
        };
        if !allowed {
            return Ok(data.update_rate);
        }
    }
    let range = if data.detection_range > 0.0 {
        data.detection_range
    } else {
        o.vision_range
    };
    let mine = controlling_player(list, ctx, object);
    let mut found_someone = false;
    // `iterateObjectsInRange(self, range, FROM_CENTER_2D)` searches the
    // partition's cells, so an object registered again this frame (a
    // hijacker whose vehicle has just died) is not found until the
    // partition's next update has put it in them.
    let off_map = o.off_map;
    let found = crate::partition::objects_in_range(
        list,
        object,
        range,
        crate::partition::DistanceCalc::Center2d,
        |other| {
            let them = &list.objects[other];
            let stealthy = them.status & OBJECT_STATUS_STEALTHED != 0
                || (is_garrisonable(list, ctx, other)
                    && list.riders_of(other).into_iter().any(|r| {
                        kind_of!(
                            &ctx.things.templates[list.objects[r].template],
                            "STEALTH_GARRISON"
                        )
                    }));
            if !stealthy || relationship(list, ctx, object, other) == Relationship::Allies {
                return Ok(false);
            }
            let kind_of = ctx.things.templates[them.template].kind_of;
            Ok(
                kind_of & data.extra_detect_kind_of == data.extra_detect_kind_of
                    && kind_of & data.extra_detect_kind_of_not == 0
                    && them.off_map == off_map,
            )
        },
    )?;
    for other in found {
        let them = &list.objects[other];
        if them.effectively_dead {
            continue;
        }
        if let Some((module, stealth)) = stealth_of(list, ctx, other) {
            found_someone = true;
            // Newly revealed: each side's client feedback
            // (`StealthDetectorUpdate.cpp:222-302`).
            let them = &list.objects[other];
            if them.status & OBJECT_STATUS_DETECTED == 0 {
                let thing = &ctx.things.templates[them.template];
                let mine_like = ["MINE", "BOOBY_TRAP", "DEMOTRAP"]
                    .iter()
                    .any(|&k| is_kind_of(thing, k));
                let event = crate::fx_events::FxEvent::StealthRevealed {
                    target: them.id,
                    position: them.position,
                    detector_player: mine,
                    target_player: controlling_player(list, ctx, other),
                    mine_like,
                    enemy_eva: stealth.enemy_detection_eva_event,
                    own_eva: stealth.own_detection_eva_event,
                };
                list.fx_events.push(event);
            }
            mark_as_detected(list, ctx, other, module, stealth, data.update_rate + 1)?;
        } else if is_garrisonable(list, ctx, other) {
            let riders = list.riders_of(other);
            for rider in riders {
                let Some((module, stealth)) = stealth_of(list, ctx, rider) else {
                    continue;
                };
                found_someone = true;
                if controlling_player(list, ctx, rider) != mine
                    && relationship(list, ctx, object, rider) != Relationship::Allies
                {
                    mark_as_detected(list, ctx, rider, module, stealth, data.update_rate + 2)?;
                }
            }
        }
    }
    // The IR ping, louder when it found someone, and its particle systems
    // (the bright ping when it found someone, then the beacon), for a local
    // player who can see the detector (`StealthDetectorUpdate.cpp:358-411`).
    let (ping, ping_system) = if found_someone {
        (&data.loud_ping_sound, &data.ir_bright_particle_system)
    } else {
        (&data.ping_sound, &data.ir_particle_system)
    };
    let systems: Vec<Vec<u8>> = [ping_system, &data.ir_beacon_particle_system]
        .into_iter()
        .filter(|n| !n.is_empty())
        .cloned()
        .collect();
    if !ping.is_empty() || !systems.is_empty() {
        let o = &list.objects[object];
        let stealthed_owner = (o.status & OBJECT_STATUS_STEALTHED != 0).then_some(mine);
        list.fx_events
            .push(crate::fx_events::FxEvent::DetectorPing {
                object: o.id,
                event: ping.clone(),
                stealthed_owner,
                systems,
                bone: data.ir_particle_system_bone.clone(),
            });
    }
    Ok(data.update_rate)
}

/// The transition of `StealthUpdate::update`: over its frames the model
/// changes at the halfway point. True when a disguise has just finished
/// coming off, which turns the stealth off too. A mine, which never
/// transitions, is left out of this as in the original.
fn update_disguise_transition(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &StealthUpdateModuleData,
) -> io::Result<bool> {
    if kind_of!(&ctx.things.templates[list.objects[object].template], "MINE") {
        return Ok(false);
    }
    let ModuleState::Stealth {
        disguise_transition_frames,
        transitioning_to_disguise,
        disguise_halfpoint_reached,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a stealth module");
    };
    if *disguise_transition_frames == 0 {
        return Ok(false);
    }
    *disguise_transition_frames -= 1;
    let total = if *transitioning_to_disguise {
        data.disguise_transition_frames
    } else {
        data.disguise_reveal_transition_frames
    };
    let factor = 1.0 - (*disguise_transition_frames as f32 / total as f32);
    let change = factor >= 0.5 && !*disguise_halfpoint_reached;
    if change {
        *disguise_halfpoint_reached = true;
    }
    let (left, gaining) = (*disguise_transition_frames, *transitioning_to_disguise);
    if change {
        change_visual_disguise(list, ctx, object, module)?;
    }
    if left == 0 && !gaining {
        if let ModuleState::Stealth { enabled, .. } =
            &mut list.objects[object].modules[module].state
        {
            *enabled = false;
        }
        set_stealth_status(list, ctx, object, OBJECT_STATUS_STEALTHED, false);
        set_stealth_status(list, ctx, object, OBJECT_STATUS_DETECTED, false);
        return Ok(true);
    }
    Ok(false)
}

/// `StealthUpdate::changeVisualDisguise`: the unit is or is no longer
/// disguised. Its drawable is replaced by one of the template it looks like
/// (or of its own again), which the art lookups then use
/// ([`crate::art::drawable_template`]). Its physics stop as the new
/// drawable appears, both ways (`resetDynamicPhysics`).
fn change_visual_disguise(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let ModuleState::Stealth {
        disguise_as_template,
        disguise_as_player_index,
        disguised,
        drawable_template,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a stealth module");
    };
    if disguise_as_template.is_some() {
        *disguised = true;
        *drawable_template = *disguise_as_template;
        set_stealth_status(list, ctx, object, status_bit!("DISGUISED"), true);
        list.objects[object].module_conditions |= crate::art::condition_bit("DISGUISED");
        crate::physics::reset_dynamic_physics(list, ctx, object)?;
        // `recordVehicleDisguised()`.
        let player = crate::upgrade::controlling_player(list, ctx, object);
        if let Some(stats) = crate::academy::stats(ctx, player) {
            stats.vehicles_disguised += 1;
        }
    } else if *disguise_as_player_index != -1 {
        *disguise_as_player_index = -1;
        *disguised = false;
        *drawable_template = None;
        set_stealth_status(list, ctx, object, status_bit!("DISGUISED"), false);
        list.objects[object].module_conditions &= !crate::art::condition_bit("DISGUISED");
        // The reveal binds a drawable too (the original tests the stale
        // pointer to the one it just destroyed, which is not NULL), and
        // stops the physics the same way.
        crate::physics::reset_dynamic_physics(list, ctx, object)?;
    }
    Ok(())
}

/// `StealthUpdate::disguiseAsObject`: as a target (as whatever it is itself
/// disguised as), over time, or with none, out of any disguise.
pub fn disguise_as_object(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: Option<usize>,
) -> io::Result<()> {
    let Some((module, data)) = stealth_of(list, ctx, object) else {
        return Ok(());
    };
    let looks = target.map(|t| {
        let theirs = list.objects[t]
            .modules
            .iter()
            .rev()
            .find_map(|m| match m.state {
                ModuleState::Stealth {
                    disguise_as_template: Some(template),
                    disguise_as_player_index,
                    ..
                } => Some((template, disguise_as_player_index)),
                _ => None,
            });
        theirs.unwrap_or_else(|| {
            (
                list.objects[t].template,
                controlling_player(list, ctx, t) as i32,
            )
        })
    });
    let ModuleState::Stealth {
        enabled,
        disguise_as_template,
        disguise_as_player_index,
        transitioning_to_disguise,
        disguised,
        disguise_transition_frames,
        disguise_halfpoint_reached,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a stealth module");
    };
    match looks {
        Some((template, player)) => {
            *disguise_as_template = Some(template);
            *disguise_as_player_index = player;
            *enabled = true;
            *transitioning_to_disguise = true;
            *disguise_transition_frames = data.disguise_transition_frames;
            *disguise_halfpoint_reached = false;
            crate::body::wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
        }
        None if *disguised => {
            *disguise_as_template = None;
            *disguise_as_player_index = 0;
            *disguise_transition_frames = data.disguise_reveal_transition_frames;
            *transitioning_to_disguise = false;
            *disguise_halfpoint_reached = false;
        }
        None => {}
    }
    Ok(())
}

/// `StealthUpdate::markAsDetected`, with the default frames.
pub fn mark_as_detected_by_ability(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let Some((module, data)) = stealth_of(list, ctx, object) else {
        return Ok(());
    };
    mark_as_detected(list, ctx, object, module, data, 0)
}

/// `StealthUpdate::markAsDetected` for some frames: detected until at least
/// then, and enemies who can see it may be told to attack it, by the rules of
/// whoever owns the stealth (a rider without a `StealthUpdate` leaves the
/// original's delay and reveal order unset, so the object's own are taken).
/// A disguise comes off for good.
fn mark_as_detected(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &StealthUpdateModuleData,
    frames: u32,
) -> io::Result<()> {
    let owner = stealth_owner(list, ctx, object, data)?;
    // A rider without a `StealthUpdate` leaves the original's delay and
    // reveal order unset; the object's own are taken there.
    let own_rules = (
        data.stealth_delay,
        data.order_idle_enemies_to_attack_me_upon_reveal,
    );
    let (stealth_delay, order_idles) = if owner == object {
        own_rules
    } else {
        match stealth_of(list, ctx, owner) {
            Some((_, rider)) => (
                rider.stealth_delay,
                rider.order_idle_enemies_to_attack_me_upon_reveal,
            ),
            None => own_rules,
        }
    };
    // `isDisguised`: it has a template to look like.
    let is_disguised = matches!(
        list.objects[object].modules[module].state,
        ModuleState::Stealth {
            disguise_as_template: Some(_),
            ..
        }
    );
    if is_disguised {
        disguise_as_object(list, ctx, object, None)?;
    }
    let now = ctx.frame;
    let ModuleState::Stealth {
        detection_expires_frame,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a stealth module");
    };
    if frames == 0 {
        *detection_expires_frame = now + stealth_delay;
    } else if *detection_expires_frame < now + frames {
        *detection_expires_frame = now + frames;
    }
    if order_idles {
        wake_enemies_in_range(list, ctx, object);
    }
    Ok(())
}
