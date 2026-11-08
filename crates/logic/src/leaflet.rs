// Based on EA's EMPUpdate.cpp; see reference/ea-EMPUpdate.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `LeafletDropBehavior` from EMPUpdate.cpp: a leaflet container fires its
//! particle effect once, sleeps until its delay has passed, and then
//! disables enemy infantry and vehicles around it. Its `onDie` runs the
//! same disable at once. The particle system it creates and attaches is the
//! client's, so only its "fired once" flag is kept.
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::player::Relationship;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use iron_dunes_data::module::LeafletDropBehaviorModuleData;
use std::io;

/// `DISABLED_EMP`.
const DISABLED_EMP: usize = 2;

/// `LeafletDropBehavior::update`: the first update fires the effect (if the
/// data names one) and never repeats it. Until `m_startFrame` it sleeps
/// forever; after that it runs the disable attack and wakes each frame.
/// No logic random draws.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &LeafletDropBehaviorModuleData,
) -> io::Result<u32> {
    let ModuleState::Leaflet {
        start_frame,
        fx_fired,
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a LeafletDropBehavior");
    };
    if !*fx_fired {
        // `createParticleSystem` and `attachToObject` are the client's; the
        // flag is set even when the template names no system.
        *fx_fired = true;
    }
    let start_frame = *start_frame;
    if ctx.frame < start_frame {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    do_disable_attack(list, ctx, object, data)?;
    Ok(UPDATE_SLEEP_NONE)
}

/// `LeafletDropBehavior::onDie`: no damage-type or die-mux test, and no
/// `m_fxFired` test; the disable attack runs at once.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &LeafletDropBehaviorModuleData,
) -> io::Result<()> {
    do_disable_attack(list, ctx, object, data)
}

/// `LeafletDropBehavior::doDisableAttack`: every enemy infantry or vehicle
/// whose bounding sphere is within `AffectRadius` of the object's position
/// is disabled through `DISABLED_EMP` until now plus
/// `DisabledDuration`. The radius is measured `FROM_BOUNDINGSPHERE_3D`, and
/// the object itself is skipped. A non-positive radius does no iteration
/// (the original leaves its iterator unset there).
fn do_disable_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &LeafletDropBehaviorModuleData,
) -> io::Result<()> {
    let radius = data.radius;
    let pos = list.objects[object].position;
    if radius > 0.0 {
        let victims =
            crate::partition::objects_in_range_of_position_3d(list, pos, radius, |_| Ok(true))?;
        for victim in victims {
            if victim == object {
                continue;
            }
            let thing = &ctx.things.templates[list.objects[victim].template];
            if !is_kind_of(thing, "INFANTRY") && !is_kind_of(thing, "VEHICLE") {
                continue;
            }
            // `curVictim->getRelationship(object)`, only enemies.
            if crate::contain::relationship(list, ctx, victim, object) != Relationship::Enemies {
                continue;
            }
            let disabled_until = ctx.frame.wrapping_add(data.disabled_duration);
            crate::properties::set_disabled_until(list, ctx, victim, DISABLED_EMP, disabled_until)?;
        }
    }
    Ok(())
}
