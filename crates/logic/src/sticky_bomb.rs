// Based on EA's StickyBombUpdate.cpp and Object.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `StickyBombUpdate`: a charge that rides on what it is put on, and booby traps
//! that go off when what they are on is entered or dies. Pings are the audio's.
//! Being made by a shooter, whose AI's goal would have it from `onObjectCreated`,
//! is left to the special abilities that place them (`SpecialAbilityUpdate`).

use crate::art::object_transform;
use crate::body::{attempt_damage, wake_module, DamageInfo};
use crate::contain::relationship;
use crate::death::{kill, status_bit};
use crate::destroy::destroy_object;
use crate::minefield::bounding_circle_radius;
use crate::module::ModuleState;
use crate::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use crate::partition::{
    boundary_distance_3d_from, objects_in_range_of_position_3d, objects_near_to_far_by_center,
};
use crate::player::Relationship;
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::module_data;
use oxide_hour_data::module::{ModuleData, StickyBombUpdateModuleData};
use oxide_hour_data::thing::GEOMETRY_NAMES;
use std::io;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: u32 = 30;
/// `BOOBY_TRAP_SCAN_RANGE`.
const BOOBY_TRAP_SCAN_RANGE: f32 = 25.0;

/// The module with its data, if the object has one.
fn sticky_bomb_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<(usize, &'a StickyBombUpdateModuleData)> {
    (0..list.objects[object].modules.len()).find_map(|module| {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::StickyBombUpdate(d)) => Some((module, d)),
            _ => None,
        }
    })
}

/// `GeometryInfo::makeRandomOffsetOnPerimeter`: only a box has one.
fn random_offset_on_perimeter(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> [f32; 3] {
    let geometry = &list.objects[object].geometry;
    if GEOMETRY_NAMES[geometry.geometry_type] != "BOX" {
        return [0.0; 3];
    }
    let (major, minor) = (geometry.major_radius, geometry.minor_radius);
    if ctx.random.real_f32(0.0, 1.0) < 0.5 {
        let x = ctx.random.real_f32(-major, major);
        let y = if ctx.random.real_f32(0.0, 1.0) < 0.5 {
            -minor
        } else {
            minor
        };
        [x, y, 0.0]
    } else {
        let y = ctx.random.real_f32(-minor, minor);
        let x = if ctx.random.real_f32(0.0, 1.0) < 0.5 {
            -major
        } else {
            major
        };
        [x, y, 0.0]
    }
}

/// `ScriptActions::doNamedSetBoobytrapped`, for each of a team's members too: a
/// charge on the victim's team, at a random place on the victim's perimeter.
pub fn set_boobytrapped(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template_name: &[u8],
    object: usize,
) -> io::Result<()> {
    let Some(template) = ctx.things.find_index(template_name) else {
        return Ok(());
    };
    let team = list.objects[object].team;
    let boobytrap = new_object(list, ctx, template, Some(team), 0)?;
    let Some((module, data)) = sticky_bomb_module(list, ctx, boobytrap) else {
        return Ok(());
    };
    let offset = random_offset_on_perimeter(list, ctx, object);
    let pos = object_transform(list, object).transform_vector(offset);
    init_sticky_bomb(list, ctx, boobytrap, module, data, object, None, Some(pos))
}

/// `StickyBombUpdate::initStickyBomb`, which a special ability calls after it
/// makes its charge: on the target, or on the ground where the bomber stands
/// for an immobile target. Whether the charge has the sticky bomb module.
pub fn place_on_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bomb: usize,
    target: usize,
    bomber: Option<usize>,
) -> io::Result<bool> {
    let Some((module, data)) = sticky_bomb_module(list, ctx, bomb) else {
        return Ok(false);
    };
    init_sticky_bomb(list, ctx, bomb, module, data, target, bomber, None)?;
    Ok(true)
}

/// `StickyBombUpdate::initStickyBomb` with no bomber: the target is its
/// producer. A timer pings on each whole second to its end; otherwise in a
/// second. Given a place, it is on the ground there; otherwise on the target,
/// or on the ground where the bomber stands for an immobile target.
#[allow(clippy::too_many_arguments)]
fn init_sticky_bomb(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bomb: usize,
    module: usize,
    data: &StickyBombUpdateModuleData,
    target: usize,
    bomber: Option<usize>,
    specific_pos: Option<[f32; 3]>,
) -> io::Result<()> {
    let id = list.objects[target].id;
    list.objects[bomb].producer = id;
    let now = ctx.frame;
    let lifetime = list.objects[bomb]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Lifetime { die_frame } => Some(die_frame),
            _ => None,
        });
    let (die_frame, next_ping_frame) = match lifetime {
        Some(die_frame) => {
            let pings = die_frame.wrapping_sub(now) / LOGICFRAMES_PER_SECOND;
            (
                die_frame,
                die_frame.wrapping_sub(pings * LOGICFRAMES_PER_SECOND),
            )
        }
        None => (0, now + LOGICFRAMES_PER_SECOND),
    };
    list.objects[bomb].modules[module].state = ModuleState::StickyBomb {
        target: id,
        die_frame,
        next_ping_frame,
    };
    wake_module(list, ctx, bomb, module, UPDATE_SLEEP_NONE);
    let mut pos = list.objects[target].position;
    if let Some(specific) = specific_pos {
        pos = specific;
        pos[2] = ground_height(ctx.terrain, pos[0], pos[1]);
    } else if kind_of!(
        &ctx.things.templates[list.objects[target].template],
        "IMMOBILE"
    ) {
        // A charge a bomber puts on a structure stays where it was put, for
        // a mine clearing unit to reach, rather than riding the structure.
        if let Some(bomber) = bomber {
            pos = list.objects[bomber].position;
            pos[2] = ground_height(ctx.terrain, pos[0], pos[1]);
        } else {
            pos[2] += data.offset_z;
        }
    } else {
        pos[2] += data.offset_z;
    }
    set_position(list, ctx, bomb, pos)?;
    let thing = &ctx.things.templates[list.objects[bomb].template];
    if kind_of!(thing, "BOOBY_TRAP") {
        list.objects[target].status |= status_bit!("BOOBY_TRAPPED");
    }
    Ok(())
}

/// `StickyBombUpdate::detonate`, for a remote charge the ability picks:
/// its target may already be gone, in which case only the charge dies.
pub fn detonate_charge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bomb: usize,
) -> io::Result<()> {
    let Some((module, data)) = sticky_bomb_module(list, ctx, bomb) else {
        return Ok(());
    };
    let target = target_of(list, bomb, module);
    match list.find(target) {
        Some(on) => detonate(list, ctx, bomb, on, data),
        None => kill(list, ctx, bomb),
    }
}

fn target_of(list: &ObjectList, object: usize, module: usize) -> ObjectId {
    match list.objects[object].modules[module].state {
        ModuleState::StickyBomb { target, .. } => target,
        _ => unreachable!("a sticky bomb's module"),
    }
}

/// `StickyBombUpdate::update`: it goes with a dead target. It stays on the
/// ground by what cannot move, and rides on what can. Each second it pings
/// (its `UnitBombPing`, the audio's).
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &StickyBombUpdateModuleData,
) -> io::Result<u32> {
    if let Some(target) = list.find(target_of(list, object, module)) {
        let t = &list.objects[target];
        if t.effectively_dead {
            destroy_object(list, ctx, object)?;
            return Ok(UPDATE_SLEEP_NONE);
        }
        let pos = if kind_of!(&ctx.things.templates[t.template], "IMMOBILE") {
            let [x, y, _] = list.objects[object].position;
            [x, y, ground_height(ctx.terrain, x, y)]
        } else {
            let [x, y, z] = t.position;
            [x, y, z + data.offset_z]
        };
        set_position(list, ctx, object, pos)?;
    }
    let now = ctx.frame;
    let mut ping = false;
    if let ModuleState::StickyBomb {
        next_ping_frame, ..
    } = &mut list.objects[object].modules[module].state
    {
        if now >= *next_ping_frame {
            *next_ping_frame += LOGICFRAMES_PER_SECOND;
            ping = true;
        }
    }
    // The "ping": the template's `UnitBombPing` following the bomb.
    if ping {
        let o = &list.objects[object];
        let thing = &ctx.things.templates[o.template];
        let id = o.id;
        list.fx_events
            .object_per_unit_sound(thing, b"UnitBombPing", id);
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `Object::checkAndDetonateBoobyTrap`: the nearest booby trap on it goes off,
/// unless the one setting it off is its friend. Whether it did.
pub fn check_and_detonate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    victim: Option<usize>,
) -> io::Result<bool> {
    let o = &list.objects[object];
    if o.status & status_bit!("BOOBY_TRAPPED") == 0 {
        return Ok(false);
    }
    let (id, pos, off_map) = (o.id, o.position, o.off_map);
    let range = BOOBY_TRAP_SCAN_RANGE + bounding_circle_radius(&o.geometry);
    let found = objects_near_to_far_by_center(list, pos, range, |other| {
        let x = &list.objects[other];
        Ok(kind_of!(&ctx.things.templates[x.template], "BOOBY_TRAP") && x.off_map == off_map)
    })?;
    let Some(bomb) = found.into_iter().find(|&b| list.objects[b].producer == id) else {
        return Ok(false);
    };
    let Some((_, data)) = sticky_bomb_module(list, ctx, bomb) else {
        return Ok(false);
    };
    if let Some(victim) = victim {
        if relationship(list, ctx, bomb, victim) == Relationship::Allies {
            return Ok(false);
        }
    }
    detonate(list, ctx, bomb, object, data)?;
    Ok(true)
}

/// `OpenContain::addToContain`: a mined container goes off as an enemy enters;
/// whether that leaves either of them dead, which cancels the entry.
pub(crate) fn stopped_by_booby_trap(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<bool> {
    Ok(check_and_detonate(list, ctx, container, Some(rider))?
        && (list.objects[container].effectively_dead || list.objects[rider].effectively_dead))
}

/// `StickyBombUpdate::detonate`: its weapon hurts those around the thing it is
/// on, out from that thing's edge, and clears its status; then it dies, as most
/// fire their weapons in their death modules. The FX are the client's.
fn detonate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bomb: usize,
    on: usize,
    data: &StickyBombUpdateModuleData,
) -> io::Result<()> {
    if let Some(weapon) = data
        .geometry_based_damage_weapon
        .and_then(|key| ctx.weapons.get(key))
    {
        let edge = bounding_circle_radius(&list.objects[on].geometry);
        let primary_range = weapon.primary_damage_radius + edge;
        let secondary_range = weapon.secondary_damage_radius + edge;
        let radius = primary_range.max(secondary_range);
        let pos = list.objects[on].position;
        let victims = objects_in_range_of_position_3d(list, pos, radius, |_| Ok(true))?;
        for victim in victims {
            let limit = radius * radius;
            let (_, dist_sqr) = boundary_distance_3d_from(list, pos, victim, limit);
            let info = DamageInfo {
                damage_type: weapon.damage_type,
                death_type: weapon.death_type,
                source: Some(bomb),
                amount: if dist_sqr <= primary_range * primary_range {
                    weapon.primary_damage
                } else {
                    weapon.secondary_damage
                },
                kill: false,
                status_type: 0,
            };
            attempt_damage(list, ctx, victim, &info)?;
        }
    }
    if kind_of!(
        &ctx.things.templates[list.objects[bomb].template],
        "BOOBY_TRAP"
    ) {
        list.objects[on].status &= !status_bit("BOOBY_TRAPPED");
    }
    kill(list, ctx, bomb)?;
    Ok(())
}
