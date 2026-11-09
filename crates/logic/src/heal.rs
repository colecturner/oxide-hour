//! `AutoFindHealingUpdate`, a computer player's idle, hurt unit looking for
//! a heal pad every so often, `AutoHealBehavior`, healing itself or
//! others, `CountermeasuresBehavior`, an aircraft's flares against
//! missiles, `PointDefenseLaserUpdate`, a laser shooting them down, and
//! `CleanupHazardUpdate`, a unit cleaning up toxins and radiation.

use crate::ai::OBJECT_STATUS_AIRBORNE_TARGET;
use crate::body::attempt_healing;
use crate::contain::relationship;
use crate::demo_trap::WEAPONSET_VETERAN;
use crate::game_logic::is_kind_of;
use crate::module::{CommandSource, ModuleState};
use crate::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{center_distance_sqr_2d, objects_in_range_of_position};
use crate::player::PlayerType;
use crate::player::Relationship;
use crate::propaganda::attempt_healing_from_sole_benefactor;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::controlling_player;
use iron_dunes_data::module::{
    AutoFindHealingUpdateModuleData, AutoHealBehaviorModuleData, CleanupHazardUpdateModuleData,
    PointDefenseLaserUpdateModuleData,
};
use iron_dunes_data::weapon::{WeaponTemplate, WEAPON_ANTI_GROUND, WEAPON_BONUS_FIELD_NAMES};
use std::io;

const OBJECT_STATUS_SOLD: u128 = 1 << 19;
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;
const OBJECT_STATUS_DISGUISED: u128 = 1 << 43;

/// `AutoFindHealingUpdate::update`, every frame: nothing for a human
/// player's unit; otherwise it waits its scan frames between scans. A
/// scan needs an AI and is over unless the body (an inactive one has no
/// health) is at most the never heal fraction of its maximum; then the
/// unit, if idle, looks for the closest heal pad whose centre is in its
/// scan range, and enters one it can get healed at.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &AutoFindHealingUpdateModuleData,
) -> io::Result<u32> {
    let player = controlling_player(list, ctx, object);
    if ctx.players.players[player].player_type == PlayerType::Human {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let o = &mut list.objects[object];
    let ModuleState::AutoFindHealing { next_scan_frames } = &mut o.modules[module].state else {
        unreachable!("an AutoFindHealingUpdate");
    };
    if *next_scan_frames > 0 {
        *next_scan_frames -= 1;
        return Ok(UPDATE_SLEEP_NONE);
    }
    *next_scan_frames = data.scan_frames as i32;
    let ai = o.modules.iter().rev().find_map(|m| match &m.state {
        ModuleState::Ai(ai) => Some(ai),
        _ => None,
    });
    let Some(ai) = ai else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    let idle = ai.is_idle();
    let (health, max_health) = o
        .body
        .and_then(|b| match &o.modules[b].state {
            ModuleState::ActiveBody(body) => Some((body.current_health, body.max_health)),
            _ => None,
        })
        .unwrap_or((0.0, 0.0));
    if health > max_health * data.never_heal || !idle {
        return Ok(UPDATE_SLEEP_NONE);
    }
    // scanClosestTarget: the closest heal pad whose centre is in range,
    // the first the iterator yields of those as close.
    let pos = list.objects[object].position;
    let mut best: Option<(usize, f32)> = None;
    for other in objects_in_range_of_position(list, pos, data.scan_range, |_| Ok(true))? {
        if !is_kind_of(
            &ctx.things.templates[list.objects[other].template],
            "HEAL_PAD",
        ) {
            continue;
        }
        let dist = center_distance_sqr_2d(list, object, other);
        if best.is_none_or(|(_, closest)| dist < closest) {
            best = Some((other, dist));
        }
    }
    let Some((heal_pad, _)) = best else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    if can_get_healed_at(list, ctx, object, heal_pad, health, max_health) {
        let module = crate::pathfind::ai_module(list, object).expect("an AI module");
        crate::ai::moving::ai_get_healed(
            list,
            ctx,
            object,
            module,
            heal_pad,
            crate::module::CommandSource::Ai,
        )?;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `ActionManager::canGetHealedAt`, for the AI's command (so no shroud
/// stops it): infantry at an allied heal pad, neither under construction
/// nor sold nor dead, with health to gain.
fn can_get_healed_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    heal_pad: usize,
    health: f32,
    max_health: f32,
) -> bool {
    let (o, pad) = (&list.objects[object], &list.objects[heal_pad]);
    relationship(list, ctx, object, heal_pad) == Relationship::Allies
        && !pad.effectively_dead
        && o.status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
        && pad.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) == 0
        && is_kind_of(&ctx.things.templates[o.template], "INFANTRY")
        && health != max_health
}

/// An object's body health and maximum: an inactive body (or none) has
/// neither.
fn health(list: &ObjectList, object: usize) -> (f32, f32) {
    let o = &list.objects[object];
    o.body
        .and_then(|b| match &o.modules[b].state {
            ModuleState::ActiveBody(body) => Some((body.current_health, body.max_health)),
            _ => None,
        })
        .unwrap_or((0.0, 0.0))
}

/// `AutoHealBehavior::update`. Stopped, without its upgrade, or dead, it
/// sleeps forever. Healing the whole player, it finds each living object
/// of the controlling player of the kinds healed (but itself if it
/// skips itself) below its maximum health, then sleeps its delay; with
/// no radius it heals only itself if hurt, sleeping its delay, and
/// otherwise sleeps forever until damaged; with a radius it finds such
/// living allies within it across the ground, then sleeps its delay, or
/// forever if it heals in a single burst; either way only objects on the
/// map exactly when it is. Each is healed: within a radius from this
/// healer alone for its delay.
pub(crate) fn update_auto_heal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &AutoHealBehaviorModuleData,
) -> io::Result<u32> {
    let o = &list.objects[object];
    let m = &o.modules[module];
    let ModuleState::AutoHeal { stopped, .. } = m.state else {
        unreachable!("an AutoHealBehavior");
    };
    if stopped {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if !m.upgrade.as_ref().is_some_and(|u| u.executed) || o.effectively_dead {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let healable = |other: usize| {
        let o = &list.objects[other];
        let kind_of = ctx.things.templates[o.template].kind_of;
        let (health, max_health) = health(list, other);
        !o.effectively_dead
            && o.off_map == list.objects[object].off_map
            && !(data.skip_self_for_healing && other == object)
            && kind_of & data.kind_of != 0
            && kind_of & data.forbidden_kind_of == 0
            && health < max_health
    };
    let to_heal: Vec<usize> = if data.affects_whole_player {
        let player = controlling_player(list, ctx, object);
        (0..list.objects.len())
            .filter(|&other| {
                list.is_live(other)
                    && controlling_player(list, ctx, other) == player
                    && healable(other)
            })
            .collect()
    } else if data.radius == 0.0 {
        let (health, max_health) = health(list, object);
        if health >= max_health {
            return Ok(UPDATE_SLEEP_FOREVER);
        }
        vec![object]
    } else {
        let [x, y, _] = list.objects[object].position;
        let registered = |other: usize| list.partition.data.get(other).is_some_and(Option::is_some);
        (0..list.objects.len())
            .filter(|&other| {
                let [ox, oy, _] = list.objects[other].position;
                let (dx, dy) = (ox - x, oy - y);
                registered(other)
                    && dx * dx + dy * dy <= data.radius * data.radius
                    && relationship(list, ctx, object, other) == Relationship::Allies
                    && healable(other)
            })
            .collect()
    };
    let amount = data.healing_amount as f32;
    for other in to_heal {
        if data.radius == 0.0 {
            attempt_healing(list, ctx, other, amount, Some(object))?;
        } else {
            attempt_healing_from_sole_benefactor(
                list,
                ctx,
                other,
                amount,
                object,
                data.healing_delay,
            )?;
        }
        let now = ctx.frame;
        let ModuleState::AutoHeal {
            soonest_heal_frame, ..
        } = &mut list.objects[object].modules[module].state
        else {
            unreachable!("an AutoHealBehavior");
        };
        *soonest_heal_frame = now + data.healing_delay;
    }
    Ok(
        if !data.affects_whole_player && data.radius != 0.0 && data.single_burst {
            UPDATE_SLEEP_FOREVER
        } else {
            data.healing_delay
        },
    )
}

/// The laser's state: its tracked target, whether it is in range, and
/// its scan and shot counts.
struct Laser {
    best_target: ObjectId,
    in_range: bool,
    next_scan_frames: i32,
    next_shot_available_in_frames: i32,
}

fn laser(list: &ObjectList, object: usize, module: usize) -> Laser {
    let ModuleState::PointDefenseLaser {
        best_target,
        in_range,
        next_scan_frames,
        next_shot_available_in_frames,
    } = list.objects[object].modules[module].state
    else {
        unreachable!("a PointDefenseLaserUpdate");
    };
    Laser {
        best_target,
        in_range,
        next_scan_frames,
        next_shot_available_in_frames,
    }
}

fn set_laser(list: &mut ObjectList, object: usize, module: usize, l: &Laser) {
    list.objects[object].modules[module].state = ModuleState::PointDefenseLaser {
        best_target: l.best_target,
        in_range: l.in_range,
        next_scan_frames: l.next_scan_frames,
        next_shot_available_in_frames: l.next_shot_available_in_frames,
    };
}

/// `WeaponTemplate::getAttackRange` with no bonus
/// (`RATIONALIZE_ATTACK_RANGE`): a quarter cell short, at least 0.
fn attack_range(weapon: &WeaponTemplate) -> f32 {
    (weapon.attack_range - 10.0 * 0.25).max(0.0)
}

fn center_distance_2d(list: &ObjectList, a: usize, b: usize) -> f32 {
    f64::from(center_distance_sqr_2d(list, a, b)).sqrt() as f32
}

/// `PointDefenseLaserUpdate::scanClosestTarget`: of the objects whose
/// centres are in its scan range, those of its primary (else secondary)
/// target kinds, airborne unless its weapon hits the ground, its enemies
/// and not hidden by stealth; the closest of the primary ones in firing
/// range, else of the secondary ones, else the closest out of range
/// (its velocity prediction measures the same distance again). The
/// first the iterator yields wins a tie.
fn scan_closest_target(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    data: &PointDefenseLaserUpdateModuleData,
    weapon: &WeaponTemplate,
    l: &mut Laser,
) -> io::Result<Option<usize>> {
    let fire_range = attack_range(weapon);
    let mut in_range: [Option<(usize, f32)>; 2] = [None, None];
    let mut out_of_range: [Option<(usize, f32)>; 2] = [None, None];
    let pos = list.objects[object].position;
    for other in objects_in_range_of_position(list, pos, data.scan_range, |_| Ok(true))? {
        let them = &list.objects[other];
        let kind_of = ctx.things.templates[them.template].kind_of;
        let index = if kind_of & data.primary_target_kind_of != 0 {
            0
        } else if kind_of & data.secondary_target_kind_of != 0 {
            1
        } else {
            continue;
        };
        if them.status & OBJECT_STATUS_AIRBORNE_TARGET == 0
            && weapon.anti_mask & WEAPON_ANTI_GROUND == 0
        {
            continue;
        }
        if relationship(list, ctx, object, other) != Relationship::Enemies {
            continue;
        }
        let seen = OBJECT_STATUS_DETECTED | OBJECT_STATUS_DISGUISED;
        if them.status & OBJECT_STATUS_STEALTHED != 0 && them.status & seen == 0 {
            continue;
        }
        let dist = center_distance_2d(list, object, other);
        if dist <= fire_range {
            if in_range[index].is_none_or(|(_, d)| dist < d) {
                in_range[index] = Some((other, dist));
            }
        } else if in_range[index].is_none() && out_of_range[index].is_none_or(|(_, d)| dist < d) {
            out_of_range[index] = Some((other, dist));
        }
    }
    let best = [
        (in_range[0], true),
        (in_range[1], true),
        (out_of_range[0], false),
        (out_of_range[1], false),
    ]
    .into_iter()
    .find_map(|(best, is_in_range)| best.map(|(o, _)| (o, is_in_range)));
    match best {
        Some((target, is_in_range)) => {
            l.best_target = list.objects[target].id;
            l.in_range = is_in_range;
            Ok(Some(target))
        }
        None => {
            l.best_target = INVALID_ID;
            l.in_range = false;
            Ok(None)
        }
    }
}

/// `PointDefenseLaserUpdate::fireWhenReady`: a tracked target out of
/// firing range that was in range is dropped, scanning again after a
/// random 0 to 3 frames (at once on 0, then not shooting this frame).
/// Then, its shot timer run down, it fires a new weapon at a live target
/// in range and restarts the timer; a target then dead is dropped the
/// same way.
fn fire_when_ready(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &PointDefenseLaserUpdateModuleData,
    weapon: &WeaponTemplate,
    l: &mut Laser,
) -> io::Result<()> {
    let mut target = list.find(l.best_target);
    if let Some(t) = target {
        if center_distance_2d(list, object, t) < attack_range(weapon) {
            l.in_range = true;
        } else if l.in_range {
            l.next_scan_frames = ctx.random.inclusive_i32(0, 3);
            l.best_target = INVALID_ID;
            if l.next_scan_frames == 0 {
                scan_closest_target(list, ctx, object, data, weapon, l)?;
                l.next_scan_frames = data.scan_frames as i32;
                target = None;
            }
        } else {
            l.in_range = false;
        }
    }
    if l.next_shot_available_in_frames > 0 {
        l.next_shot_available_in_frames -= 1;
        return Ok(());
    }
    if let (Some(t), true) = (target, l.in_range) {
        if !list.objects[t].effectively_dead {
            crate::weapon::fire_temp_weapon_at_object(list, ctx, object, weapon, t)?;
            // The bonus here is a new one, of no effect.
            let bonus = [1.0; WEAPON_BONUS_FIELD_NAMES.len()];
            l.next_shot_available_in_frames =
                crate::weapon::delay_between_shots(ctx, weapon, &bonus);
        }
        if !list.objects[t].effectively_dead {
            return Ok(());
        }
        l.next_scan_frames = ctx.random.inclusive_i32(0, 3);
        l.best_target = INVALID_ID;
        if l.next_scan_frames == 0 {
            scan_closest_target(list, ctx, object, data, weapon, l)?;
            l.next_scan_frames = data.scan_frames as i32;
        }
    }
    Ok(())
}

/// `PointDefenseLaserUpdate::update`: a dead laser sleeps forever. While
/// its scan count runs down it fires at its tracked target when ready
/// ([`fire_when_ready`]); then it scans again ([`scan_closest_target`]),
/// firing at once at what it finds. It updates every frame.
pub(crate) fn update_point_defense_laser(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PointDefenseLaserUpdateModuleData,
) -> io::Result<u32> {
    if list.objects[object].effectively_dead {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let weapon = data
        .weapon
        .and_then(|w| ctx.weapons.get(w))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a point defense laser without its weapon",
            )
        })?;
    let mut l = laser(list, object, module);
    if l.next_scan_frames > 0 {
        l.next_scan_frames -= 1;
        fire_when_ready(list, ctx, object, data, weapon, &mut l)?;
    } else {
        l.next_scan_frames = data.scan_frames as i32;
        if scan_closest_target(list, ctx, object, data, weapon, &mut l)?.is_some() {
            fire_when_ready(list, ctx, object, data, weapon, &mut l)?;
        }
    }
    set_laser(list, object, module, &l);
    Ok(UPDATE_SLEEP_NONE)
}

/// `CleanupHazardUpdate`'s state, as a copy to read.
#[derive(Clone, Copy)]
struct Hazard {
    best_target: crate::object::ObjectId,
    next_scan_frames: i32,
    next_shot_available_in_frames: i32,
    in_range: bool,
    move_range: f32,
    pos: [f32; 3],
}

fn hazard(list: &ObjectList, object: usize, module: usize) -> Hazard {
    match list.objects[object].modules[module].state {
        ModuleState::CleanupHazard {
            best_target,
            next_scan_frames,
            next_shot_available_in_frames,
            in_range,
            move_range,
            pos,
        } => Hazard {
            best_target,
            next_scan_frames,
            next_shot_available_in_frames,
            in_range,
            move_range,
            pos,
        },
        _ => unreachable!("a CleanupHazardUpdate"),
    }
}

fn set_hazard(list: &mut ObjectList, object: usize, module: usize, h: Hazard) {
    list.objects[object].modules[module].state = ModuleState::CleanupHazard {
        best_target: h.best_target,
        next_scan_frames: h.next_scan_frames,
        next_shot_available_in_frames: h.next_shot_available_in_frames,
        in_range: h.in_range,
        move_range: h.move_range,
        pos: h.pos,
    };
}

/// `CleanupHazardUpdate::update`: cleaning an area it keeps busy while idle,
/// and a new order from anyone else gives the area up. Between scans it fires
/// at what it tracks; then it scans. Finding nothing in an area, it goes back
/// to the area's middle, and within 25 of it the area is done.
pub(crate) fn update_cleanup_hazard(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &CleanupHazardUpdateModuleData,
) -> io::Result<u32> {
    let mut h = hazard(list, object, module);
    if h.move_range > 0.0 {
        if let Some(ai) = crate::pathfind::ai_module(list, object) {
            if crate::ai::ai(list, object, ai).is_idle() {
                crate::ai::moving::ai_busy(list, ctx, object, ai, CommandSource::Ai)?;
            } else if crate::ai::ai(list, object, ai).last_command_source != CommandSource::Ai {
                h.move_range = 0.0;
                set_hazard(list, object, module, h);
                return Ok(UPDATE_SLEEP_NONE);
            }
        }
    }
    if h.next_scan_frames > 0 {
        h.next_scan_frames -= 1;
        set_hazard(list, object, module, h);
        fire_at_hazard_when_ready(list, ctx, object, module, data)?;
        return Ok(UPDATE_SLEEP_NONE);
    }
    h.next_scan_frames = data.scan_frames as i32;
    set_hazard(list, object, module, h);
    if scan_closest_hazard(list, ctx, object, module, data)?.is_some() {
        fire_at_hazard_when_ready(list, ctx, object, module, data)?;
    } else if h.move_range != 0.0 {
        let Some(ai) = crate::pathfind::ai_module(list, object) else {
            return Ok(UPDATE_SLEEP_NONE);
        };
        let state = crate::ai::ai(list, object, ai);
        if state.is_idle() || state.is_busy() {
            let [x, y, _] = list.objects[object].position;
            if iron_dunes_core::fast_math::x87_hypot(x - h.pos[0], y - h.pos[1]) < 25.0 {
                let mut h = hazard(list, object, module);
                h.move_range = 0.0;
                set_hazard(list, object, module, h);
            } else {
                crate::ai::moving::ai_move_to_position(
                    list,
                    ctx,
                    object,
                    ai,
                    h.pos,
                    CommandSource::Ai,
                )?;
            }
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `CleanupHazardUpdate::scanClosestTarget`: the closest hazard, of the same
/// map status, around the area when cleaning one and around it otherwise.
fn scan_closest_hazard(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &CleanupHazardUpdateModuleData,
) -> io::Result<Option<usize>> {
    let mut h = hazard(list, object, module);
    h.best_target = INVALID_ID;
    let off_map = list.objects[object].off_map;
    let (pos, range) = if h.move_range > 0.0 {
        (h.pos, data.scan_range + h.move_range)
    } else {
        (list.objects[object].position, data.scan_range)
    };
    let list_ref = &*list;
    let best = crate::partition::closest_object_to_position(list_ref, pos, range, |other| {
        let them = &list_ref.objects[other];
        Ok(them.off_map == off_map
            && is_kind_of(&ctx.things.templates[them.template], "CLEANUP_HAZARD"))
    })?;
    if let Some(best) = best {
        h.best_target = list.objects[best].id;
    }
    set_hazard(list, object, module, h);
    Ok(best)
}

/// `CleanupHazardUpdate::fireWhenReady`: outside an area, a target gone out
/// of range after being in it forces a new scan, soon or (one time in four)
/// at once, which it does not fire at. Past the shot timer, an idle or busy
/// unit locks its weapon and attacks the target.
fn fire_at_hazard_when_ready(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &CleanupHazardUpdateModuleData,
) -> io::Result<()> {
    let mut h = hazard(list, object, module);
    let mut target = list.find(h.best_target);
    if let Some(them) = target.filter(|_| h.move_range == 0.0) {
        let fire_range = hazard_weapon_range(list, ctx, object, data);
        let [x, y, _] = list.objects[object].position;
        let [ox, oy, _] = list.objects[them].position;
        if iron_dunes_core::fast_math::x87_hypot(x - ox, y - oy) < fire_range {
            h.in_range = true;
        } else if h.in_range {
            h.next_scan_frames = ctx.random.inclusive_i32(0, 3);
            h.best_target = INVALID_ID;
            if h.next_scan_frames == 0 {
                set_hazard(list, object, module, h);
                scan_closest_hazard(list, ctx, object, module, data)?;
                h = hazard(list, object, module);
                h.next_scan_frames = data.scan_frames as i32;
                target = None;
            }
        } else {
            h.in_range = false;
        }
    }
    if h.next_shot_available_in_frames > 0 {
        h.next_shot_available_in_frames -= 1;
        set_hazard(list, object, module, h);
        return Ok(());
    }
    set_hazard(list, object, module, h);
    if let (Some(target), Some(ai)) = (target, crate::pathfind::ai_module(list, object)) {
        let state = crate::ai::ai(list, object, ai);
        if state.is_idle() || state.is_busy() {
            crate::weapon::set_weapon_lock(
                &mut list.objects[object].weapon_set,
                data.weapon_slot,
                crate::weapon::WeaponLock::Temporarily,
            );
            crate::ai::attack::ai_attack_object(list, ctx, object, ai, target)?;
        }
    }
    Ok(())
}

/// `CleanupHazardUpdate`'s `m_weaponTemplate`: `onObjectCreated` adds the
/// veteran set flag (`setWeaponSetFlag`, which does not clear the production
/// level) and caches the weapon in the module's slot. The object's loaded
/// weapons are the AI's, rebuilt as its flags change and empty until it first
/// attacks, so resolve the set the creation flag chose instead of reading the
/// live slot. Without a state field for the cached template, a non-veterancy
/// flag added after creation can still re-select (the original keeps the
/// creation-time set). A unit without the weapon (an assertion in the
/// original) has none.
fn hazard_weapon_template<'a>(
    list: &ObjectList,
    ctx: &'a NewObjectContext<'_>,
    object: usize,
    data: &CleanupHazardUpdateModuleData,
) -> Option<&'a WeaponTemplate> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let flags = o.weapon_set_flags | WEAPONSET_VETERAN;
    let set = crate::object::find_weapon_template_set(thing, flags)?;
    let key = *thing
        .weapon_sets
        .get(set)?
        .weapons
        .get(data.weapon_slot)?
        .as_ref()?;
    ctx.weapons.get(key)
}

/// `m_weaponTemplate->getAttackRange` with no bonus.
fn hazard_weapon_range(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    data: &CleanupHazardUpdateModuleData,
) -> f32 {
    hazard_weapon_template(list, ctx, object, data).map_or(0.0, attack_range)
}

/// `CleanupHazardUpdate::setCleanupAreaParameters`: the range lets it move
/// from where it was told, where it goes, told by its AI so that any other
/// order calls the cleanup off.
pub(crate) fn set_cleanup_area_parameters(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
    range: f32,
) -> io::Result<()> {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::CleanupHazard { .. }));
    let Some(module) = module else {
        return Ok(());
    };
    let mut h = hazard(list, object, module);
    h.move_range = range;
    h.pos = pos;
    set_hazard(list, object, module, h);
    if let Some(ai) = crate::pathfind::ai_module(list, object) {
        crate::ai::moving::ai_move_to_position(list, ctx, object, ai, pos, CommandSource::Ai)?;
    }
    Ok(())
}

/// `AutoHealBehavior::stopHealing`, of the object's first one.
pub(crate) fn stop_healing(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let Some(module) = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::AutoHeal { .. }))
    else {
        return;
    };
    list.objects[object].modules[module].state = ModuleState::AutoHeal {
        stopped: true,
        soonest_heal_frame: u32::MAX,
    };
    crate::body::wake_module(list, ctx, object, module, UPDATE_SLEEP_FOREVER);
}
