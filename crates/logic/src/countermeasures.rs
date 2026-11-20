// Based on EA's CountermeasuresBehavior.cpp and Object.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `CountermeasuresBehavior`: an upgraded aircraft's flares. A missile
//! fired at it may be marked to divert to one, after a delay; volleys fly
//! out after the reaction time, until none are left.

use crate::ai::{ai, ai_mut, OBJECT_STATUS_AIRBORNE_TARGET};
use crate::module::{ModuleState, LOCOMOTORSET_SUPERSONIC};
use crate::object::{new_object, set_orientation, set_position};
use crate::object::{NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use crate::pathfind::ai_module;
use crate::physics::{apply_motive_force_of, physics_module, transfer_velocity_to};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data};
use oxide_hour_data::module::{CountermeasuresBehaviorModuleData, ModuleData};
use std::io;

/// `CountermeasuresBehavior`'s state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Countermeasures {
    /// `m_counterMeasures`: the flares out.
    pub flares: Vec<ObjectId>,
    pub available: u32,
    pub active: u32,
    pub diverted_missiles: u32,
    pub incoming_missiles: u32,
    pub reaction_frame: u32,
    pub next_volley_frame: u32,
    pub reload_frame: u32,
}

impl Countermeasures {
    /// The constructor: its volleys loaded.
    pub(crate) fn new(data: &CountermeasuresBehaviorModuleData) -> Self {
        Self {
            available: data.number_of_volleys.wrapping_mul(data.volley_size),
            ..Self::default()
        }
    }
}

fn state(list: &mut ObjectList, object: usize, module: usize) -> &mut Countermeasures {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Countermeasures(c) => c,
        _ => unreachable!("a CountermeasuresBehavior module"),
    }
}

/// The object's `CountermeasuresBehavior`, with its data.
fn behavior<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<(usize, &'a CountermeasuresBehaviorModuleData)> {
    (0..list.objects[object].modules.len()).find_map(|module| {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::CountermeasuresBehavior(d)) => Some((module, d)),
            _ => None,
        }
    })
}

/// `isUpgradeActive`.
fn is_active(list: &ObjectList, object: usize, module: usize) -> bool {
    list.objects[object].modules[module]
        .upgrade
        .as_ref()
        .is_some_and(|u| u.executed)
}

/// `Weapon`'s part: a missile launched at a unit with countermeasures, not
/// supersonic, is told of them. Then `reportMissileForCountermeasures`:
/// with any flares left, it may be diverted, after a delay; the first
/// volley waits for the reaction time, or it would look too artificial.
pub(crate) fn report_missile(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    victim: usize,
    missile: usize,
) {
    let Some((module, d)) = behavior(list, ctx, victim) else {
        return;
    };
    if !is_active(list, victim, module) {
        return;
    }
    let Some(ai_at) = ai_module(list, victim) else {
        return;
    };
    if ai(list, victim, ai_at).current_locomotor_set == Some(LOCOMOTORSET_SUPERSONIC) {
        return;
    }
    let now = ctx.frame;
    let c = state(list, victim, module);
    c.incoming_missiles += 1;
    if c.available + c.active == 0 || ctx.random.real_f32(0.0, 1.0) >= d.evasion_rate {
        return;
    }
    if crate::projectile::pui(list, ctx, missile).is_none() {
        return;
    }
    // Only a guided missile has any use for the number.
    if let Some(at) = ai_module(list, missile) {
        if let Some(m) = ai_mut(list, missile, at).missile.as_mut() {
            m.frames_till_decoyed = now + d.missile_decoy_frames;
        }
    }
    let c = state(list, victim, module);
    c.diverted_missiles += 1;
    if c.active == 0 && c.reaction_frame == 0 {
        c.reaction_frame = now + d.countermeasure_reaction_frames;
    }
}

/// `calculateCountermeasureToDivertTo` (the retail one): the newest flare
/// still found among the last volley's worth.
pub(crate) fn countermeasure_to_divert_to(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    victim: usize,
) -> ObjectId {
    let Some((module, d)) = behavior(list, ctx, victim) else {
        return INVALID_ID;
    };
    let flares = state(list, victim, module).flares.clone();
    flares
        .iter()
        .rev()
        .take(d.volley_size.max(1) as usize)
        .find(|&&flare| list.find(flare).is_some())
        .copied()
        .unwrap_or(INVALID_ID)
}

/// `reloadCountermeasures`, as a jet taxis to its parking place.
pub(crate) fn reload(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    if let Some((module, d)) = behavior(list, ctx, object) {
        let c = state(list, object, module);
        c.available = d.number_of_volleys.wrapping_mul(d.volley_size);
        c.reload_frame = 0;
    }
}

/// `CountermeasuresBehavior::update`: the dead, and those whose upgrade is
/// not active, sleep forever. Flares gone are forgotten. In the air, it
/// launches on the frame it reacts, then at each next volley's frame. An
/// empty one with a reload time reloads when that has passed.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &CountermeasuresBehaviorModuleData,
) -> io::Result<u32> {
    if list.objects[object].effectively_dead || !is_active(list, object, module) {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let now = ctx.frame;
    let flares = std::mem::take(&mut state(list, object, module).flares);
    let kept: Vec<ObjectId> = flares
        .into_iter()
        .filter(|&flare| list.find(flare).is_some())
        .collect();
    let c = state(list, object, module);
    c.active = kept.len() as u32;
    c.flares = kept;
    if list.objects[object].status & OBJECT_STATUS_AIRBORNE_TARGET != 0
        && state(list, object, module).available != 0
    {
        let reaction = state(list, object, module).reaction_frame;
        if reaction != 0 && reaction == now {
            launch_volley(list, ctx, object, module, d)?;
            let c = state(list, object, module);
            c.next_volley_frame = now + d.frames_between_volleys;
            c.reaction_frame = 0;
        }
        if state(list, object, module).next_volley_frame == now {
            launch_volley(list, ctx, object, module, d)?;
            state(list, object, module).next_volley_frame = now + d.frames_between_volleys;
        }
    }
    let c = state(list, object, module);
    if c.available == 0 && d.reload_frames != 0 {
        if c.reload_frame == 0 {
            c.reload_frame = now + d.reload_frames;
        } else if c.reload_frame <= now {
            reload(list, ctx, object);
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `launchVolley`'s flare direction: the aircraft's facing in the plane,
/// `Vector2::Normalize`d, then `Rotate`d by the flare's angle. `Normalize`
/// multiplies by `WWMath::Inv_Sqrt`, inlined as its fast bit-guess and
/// Newton steps (`0x65a89e`-`0x65a926` in the community-built executable),
/// not a divide by the length; `Rotate` takes the rounded `FCOS` and `FSIN`
/// (`0x65a92d`-`0x65a966`).
fn flare_direction(dir: [f32; 2], angle: f32) -> (f32, f32) {
    let len2 = dir[0] * dir[0] + dir[1] * dir[1];
    let (x, y) = if len2 != 0.0 {
        let oolen = oxide_hour_core::fast_math::inv_sqrt(len2);
        (dir[0] * oolen, dir[1] * oolen)
    } else {
        (dir[0], dir[1])
    };
    let (s, c) = oxide_hour_core::fast_math::x87_sin_cos(angle);
    (x * c - y * s, x * s + y * c)
}

/// `launchVolley`: each flare at its angle in the arc, straight back for
/// just one, flying out with the aircraft's velocity and more. A slow one
/// throws them backward.
fn launch_volley(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &CountermeasuresBehaviorModuleData,
) -> io::Result<()> {
    let volley_size = d.volley_size as f32;
    for i in 0..d.volley_size {
        let ratio = if volley_size == 1.0 {
            0.0
        } else {
            i as f32 / (volley_size - 1.0) * 2.0 - 1.0
        };
        let angle = ratio * d.volley_arc_angle;
        let dir = crate::ai::deliver::unit_direction_3d(list, object);
        let (x, y) = flare_direction([dir[0], dir[1]], angle);
        let physics = physics_module(list, ctx, object).expect("an aircraft's physics");
        let mut velocity = crate::physics::velocity_magnitude(list, object, physics);
        if velocity < 1.0 {
            velocity = -10.0;
        }
        let factor = velocity * d.volley_velocity_factor;
        let Some(template) = ctx.things.find_index(&d.flare_template_name) else {
            continue;
        };
        let player = controlling_player(list, ctx, object);
        let team = ctx.players.players[player].default_team;
        let flare = new_object(list, ctx, template, team, 0)?;
        let (position, orientation) = (
            list.objects[object].position,
            list.objects[object].orientation,
        );
        set_position(list, ctx, flare, position)?;
        set_orientation(list, ctx, flare, orientation)?;
        transfer_velocity_to(list, ctx, object, flare);
        // `vel.scale` multiplies the zero z too: a slow aircraft's negative
        // factor makes it -0.
        apply_motive_force_of(list, ctx, flare, [x * factor, y * factor, 0.0 * factor]);
        let id = list.objects[flare].id;
        let c = state(list, object, module);
        c.active += 1;
        c.available -= 1;
        c.flares.push(id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::flare_direction;

    /// In 00-41-30 a Raptor launched a three-flare volley at frame 8749; the
    /// middle flare, 2206, flies straight back. `Inv_Sqrt` of the facing's
    /// length, a hair under one, is 0x3F7FFFFF, so the normalized vector is
    /// one ulp shorter than the facing; dividing by the length kept it, and
    /// the flare's x drifted one ulp from retail's at frame 8752.
    #[test]
    fn a_flare_s_direction_is_normalized_by_the_fast_inverse_square_root() {
        let dir = [f32::from_bits(0xBF22_6B79), f32::from_bits(0xBF45_E0D5)];
        let (x, y) = flare_direction(dir, 0.0);
        assert_eq!((x.to_bits(), y.to_bits()), (0xBF22_6B78, 0xBF45_E0D4));
    }

    /// In 00-41-30 at frame 21982 a jet launched a four-flare volley.
    /// `getUnitDirectionVector3D` normalizes its x axis with `Inv_Sqrt`
    /// too: the squared length of (0xBF7A8162, 0xBE5304B4, 0) rounds to
    /// 0x3F800001 and the axis shrinks to (0xBF7A815F, 0xBE5304B2), which
    /// `launchVolley` normalizes again. Dividing by the exact length kept
    /// the axis, and flare 5679's force came out three ulps short in x.
    #[test]
    fn a_flare_s_direction_starts_from_the_fast_normalized_facing() {
        let facing = [
            f32::from_bits(0xBF7A_8162),
            f32::from_bits(0xBE53_04B4),
            0.0,
        ];
        let dir = crate::projectile::normalize(facing);
        assert_eq!(
            (dir[0].to_bits(), dir[1].to_bits()),
            (0xBF7A_815F, 0xBE53_04B2)
        );
        let (x, y) = flare_direction([dir[0], dir[1]], f32::from_bits(0xBF06_0A91));
        assert_eq!((x.to_bits(), y.to_bits()), (0xBF73_5243, 0x3E9F_21B9));
    }
}
