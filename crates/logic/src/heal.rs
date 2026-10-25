//! `AutoFindHealingUpdate`, a computer player's idle, hurt unit looking for
//! a heal pad every so often, `AutoHealBehavior`, healing itself or
//! others, `CountermeasuresBehavior`, an aircraft's flares against
//! missiles, `PointDefenseLaserUpdate`, a laser shooting them down, and
//! `CleanupHazardUpdate`, a unit cleaning up toxins and radiation.

use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::player::PlayerType;
use crate::player::Relationship;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::controlling_player;
use iron_dunes_data::module::{
    AutoFindHealingUpdateModuleData, AutoHealBehaviorModuleData, CleanupHazardUpdateModuleData,
    PointDefenseLaserUpdateModuleData,
};
use std::io;

/// `AutoFindHealingUpdate::update`, every frame: nothing for a human
/// player's unit; otherwise it waits its scan frames between scans. A
/// scan needs an AI and is over unless the body (an inactive one has no
/// health) is at most the never heal fraction of its maximum; then the
/// unit, if idle, looks for the closest heal pad
/// in its scan range. Finding one and being told to get healed is not
/// ported, so any heal pad on the map is an error: without one, the
/// search finds nothing whatever order the partition visits objects in.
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
    let heal_pad = list
        .objects
        .iter()
        .any(|other| is_kind_of(&ctx.things.templates[other.template], "HEAL_PAD"));
    if heal_pad {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a hurt unit's search for a heal pad is not ported",
        ));
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `CountermeasuresBehavior::update`: the dead, and those whose upgrade
/// is not active, sleep forever. Otherwise, with no flares out, no shot
/// to react to and no volley due, a loaded one waits every frame;
/// reloading an empty one is not ported (its reload frame is never set
/// by the constructor).
pub(crate) fn update_countermeasures(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    reload_frames: u32,
) -> io::Result<u32> {
    let o = &list.objects[object];
    let m = &o.modules[module];
    if o.effectively_dead || !m.upgrade.as_ref().is_some_and(|u| u.executed) {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let ModuleState::Countermeasures { available } = m.state else {
        unreachable!("a CountermeasuresBehavior");
    };
    if available == 0 && reload_frames != 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "reloading countermeasures is not ported",
        ));
    }
    Ok(UPDATE_SLEEP_NONE)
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
/// forever if it heals in a single burst. Healing (with the body's
/// damage state and the damage modules told) is not ported, so any
/// object to heal is an error; the off-map status is not kept, so off
/// the map nothing is skipped that the original skips, which only adds
/// errors.
pub(crate) fn update_auto_heal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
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
            && !(data.skip_self_for_healing && other == object)
            && kind_of & data.kind_of != 0
            && kind_of & data.forbidden_kind_of == 0
            && health < max_health
    };
    let found = if data.affects_whole_player {
        let player = controlling_player(list, ctx, object);
        (0..list.objects.len())
            .any(|other| controlling_player(list, ctx, other) == player && healable(other))
    } else if data.radius == 0.0 {
        let (health, max_health) = health(list, object);
        if health >= max_health {
            return Ok(UPDATE_SLEEP_FOREVER);
        }
        true
    } else {
        let [x, y, _] = list.objects[object].position;
        let registered = |other: usize| list.partition.data.get(other).is_some_and(Option::is_some);
        (0..list.objects.len()).any(|other| {
            let [ox, oy, _] = list.objects[other].position;
            let (dx, dy) = (ox - x, oy - y);
            registered(other)
                && dx * dx + dy * dy <= data.radius * data.radius
                && relationship(list, ctx, object, other) == Relationship::Allies
                && healable(other)
        })
    };
    if found {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "healing an object is not ported",
        ));
    }
    Ok(
        if !data.affects_whole_player && data.radius != 0.0 && data.single_burst {
            UPDATE_SLEEP_FOREVER
        } else {
            data.healing_delay
        },
    )
}

/// `PointDefenseLaserUpdate::update`: a dead laser sleeps forever. While
/// its scan count runs down it fires at its tracked target when ready
/// (it tracks none, so its shot timer only runs down); then it scans
/// again, for the closest enemy of its primary, else secondary, target
/// kinds in its scan range. That scan's other filters (an airborne
/// target for an anti-air laser, seen through stealth) and the firing
/// are not ported: any enemy of those kinds whose centre is about in
/// range is an error. It updates every frame.
pub(crate) fn update_point_defense_laser(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &PointDefenseLaserUpdateModuleData,
) -> io::Result<u32> {
    if list.objects[object].effectively_dead {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let ModuleState::PointDefenseLaser {
        next_scan_frames,
        next_shot_available_in_frames,
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a PointDefenseLaserUpdate");
    };
    if *next_scan_frames > 0 {
        *next_scan_frames -= 1;
        if *next_shot_available_in_frames > 0 {
            *next_shot_available_in_frames -= 1;
        }
        return Ok(UPDATE_SLEEP_NONE);
    }
    *next_scan_frames = data.scan_frames as i32;
    let kinds = data.primary_target_kind_of | data.secondary_target_kind_of;
    let [x, y, _] = list.objects[object].position;
    // A little more than the range, for the cells' rounding.
    let range = data.scan_range + 1.0;
    for other in 0..list.objects.len() {
        if !list.partition.data.get(other).is_some_and(Option::is_some) {
            continue;
        }
        let them = &list.objects[other];
        let [ox, oy, _] = them.position;
        if (ox - x) * (ox - x) + (oy - y) * (oy - y) > range * range
            || ctx.things.templates[them.template].kind_of & kinds == 0
        {
            continue;
        }
        if relationship(list, ctx, object, other) == Relationship::Enemies {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a point defense laser's target is not ported",
            ));
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `CleanupHazardUpdate::update`, with no area to clean (only a command
/// gives one): while its scan count runs down it would attack its
/// tracked hazard (it tracks none, so its shot timer only runs down);
/// then it scans again for the closest hazard in its scan range. Its
/// map status filter and the attack are not ported: any hazard whose
/// centre is about in range is an error. It updates every frame.
pub(crate) fn update_cleanup_hazard(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &CleanupHazardUpdateModuleData,
) -> io::Result<u32> {
    let ModuleState::CleanupHazard {
        next_scan_frames,
        next_shot_available_in_frames,
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a CleanupHazardUpdate");
    };
    if *next_scan_frames > 0 {
        *next_scan_frames -= 1;
        if *next_shot_available_in_frames > 0 {
            *next_shot_available_in_frames -= 1;
        }
        return Ok(UPDATE_SLEEP_NONE);
    }
    *next_scan_frames = data.scan_frames as i32;
    let [x, y, _] = list.objects[object].position;
    // A little more than the range, for the cells' rounding.
    let range = data.scan_range + 1.0;
    for other in 0..list.objects.len() {
        if !list.partition.data.get(other).is_some_and(Option::is_some) {
            continue;
        }
        let them = &list.objects[other];
        let [ox, oy, _] = them.position;
        if (ox - x) * (ox - x) + (oy - y) * (oy - y) <= range * range
            && is_kind_of(&ctx.things.templates[them.template], "CLEANUP_HAZARD")
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "cleaning up a hazard is not ported",
            ));
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}
