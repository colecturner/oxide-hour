// Based on EA's TensileFormationUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TensileFormationUpdate`: a springy formation, like an avalanche, whose
//! members pull each other along and topple what lies in their way.

use crate::art::condition_bit;
use crate::body::{self, set_damage_state, BODY_DAMAGED, BODY_RUBBLE};
use crate::object::{
    set_orientation, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use crate::partition::{closest_object_to_position, objects_in_range, DistanceCalc};
use crate::pathfind::wall_from_footprint;
use crate::terrain::{ground_height, ground_normal};
use crate::topple::topple_object;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use std::io;

const PI: f32 = std::f32::consts::PI;

/// `TensileFormationUpdate::TensileLink`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TensileLink {
    pub id: ObjectId,
    pub tensor: [f32; 3],
}

/// `TensileFormationUpdate`'s state, as its constructor leaves it.
#[derive(Debug, Clone, PartialEq)]
pub struct TensileFormation {
    pub links: [TensileLink; 4],
    pub inertia: [f32; 3],
    pub enabled: bool,
    pub links_inited: bool,
    pub motionless_counter: u32,
    pub life: u32,
    pub lowest_slide_elevation: f32,
}

impl TensileFormation {
    /// `TensileFormationUpdate`'s constructor: disabled or not as the INI
    /// says, no links, no inertia and its slide elevation at 255. It sets
    /// no wake frame, so the module's first update is the first frame.
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            links: std::array::from_fn(|_| TensileLink {
                id: INVALID_ID,
                tensor: [0.0; 3],
            }),
            inertia: [0.0; 3],
            enabled,
            links_inited: false,
            motionless_counter: 0,
            life: 0,
            lowest_slide_elevation: 255.0,
        }
    }

    /// `setEnabled`: only the flag, no wake frame.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }
}

impl Default for TensileFormation {
    fn default() -> Self {
        Self::new(false)
    }
}

fn tensile(list: &ObjectList, object: usize, module: usize) -> &TensileFormation {
    match &list.objects[object].modules[module].state {
        crate::module::ModuleState::TensileFormation(t) => t,
        _ => unreachable!("a TensileFormationUpdate module"),
    }
}

fn tensile_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut TensileFormation {
    match &mut list.objects[object].modules[module].state {
        crate::module::ModuleState::TensileFormation(t) => t,
        _ => unreachable!("a TensileFormationUpdate module"),
    }
}

/// `getTFU`: the first `TensileFormationUpdate` module of an object.
fn tensile_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, crate::module::ModuleState::TensileFormation(_)))
}

/// `Coord3D::length`: `(Real)sqrt(x*x + y*y + z*z)`.
fn length(v: [f32; 3]) -> f32 {
    f64::from(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() as f32
}

/// `Coord3D::length` as retail inlines it in `initLinks` and the
/// tensor normalizations of `updateCollapse` (VA 0x68d238, 0x68d789,
/// 0x68d82a, 0x68d858): `z*z + y*y`, then `x*x`.
fn length_x_last(v: [f32; 3]) -> f32 {
    f64::from((v[2] * v[2] + v[1] * v[1]) + v[0] * v[0]).sqrt() as f32
}

/// `Coord3D::normalize`: divide by the length unless it is zero.
fn normalize(v: &mut [f32; 3]) {
    let len = length_x_last(*v);
    if len != 0.0 {
        v[0] /= len;
        v[1] /= len;
        v[2] /= len;
    }
}

/// `TensileFormationUpdate::initLinks`: members within 1000, from
/// `FROM_BOUNDINGSPHERE_3D`, each with its offset from here.
/// `objects_in_range` already returns retail's `ITER_FASTEST` order, the
/// reverse of the search's discovery order, which is the order
/// `SimpleObjectIterator::first()` visits; this walks it directly, as the
/// original's `iter->first()..next()` loop does. Each candidate closer
/// than every one before it is a record low and pushes the links down, so
/// `links[0]` is the last (nearest) record low and `links[1..]` the up to
/// three preceding ones, not simply the four nearest; the strict
/// comparison keeps the earlier of equal distances. Then a random
/// orientation; this is the module's only logic RNG draw.
fn init_links(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    // Set before the null check, as the original does.
    tensile_mut(list, object, module).links_inited = true;
    let my_pos = list.objects[object].position;
    let candidates = objects_in_range(
        list,
        object,
        1000.0,
        DistanceCalc::BoundingSphere3d,
        |other| Ok(tensile_module(list, other).is_some()),
    )?;
    // Retail's iterator order, so no local reversal.
    let offsets: Vec<(ObjectId, [f32; 3], f32)> = candidates
        .into_iter()
        .map(|other| {
            let their_pos = list.objects[other].position;
            let delta = [
                their_pos[0] - my_pos[0],
                their_pos[1] - my_pos[1],
                their_pos[2] - my_pos[2],
            ];
            (list.objects[other].id, delta, length_x_last(delta))
        })
        .collect();
    let state = tensile_mut(list, object, module);
    let mut closest_distance = 99999.9f32;
    for (id, delta, this_distance) in offsets {
        if closest_distance > this_distance {
            closest_distance = this_distance;
            // Push a new link.
            for t in (1..4).rev() {
                state.links[t] = state.links[t - 1].clone();
            }
            state.links[0] = TensileLink { id, tensor: delta };
        }
    }
    let angle = ctx.random.real_f32(-PI, PI);
    set_orientation(list, ctx, object, angle)
}

/// `TensileFormationUpdate::propagateDislodgement`: every member within
/// 100 takes the damaged state, then each link again. The original's
/// `enabled` parameter and its commented-out `setEnabled` do nothing.
fn propagate_dislodgement(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let candidates = objects_in_range(
        list,
        object,
        100.0,
        DistanceCalc::BoundingSphere3d,
        |other| Ok(tensile_module(list, other).is_some()),
    )?;
    // `objects_in_range` is already the iterator's order; visit it as
    // retail's `iter->first()..next()` loop does.
    for other in candidates {
        if list.objects[other].body.is_some() {
            set_damage_state(list, ctx, other, BODY_DAMAGED as usize)?;
        }
    }
    let links = tensile(list, object, module).links.clone();
    for link in links {
        let Some(other) = list.find(link.id) else {
            continue;
        };
        if list.objects[other].body.is_some() {
            set_damage_state(list, ctx, other, BODY_DAMAGED as usize)?;
        }
    }
    Ok(())
}

/// `TensileFormationUpdate::update`.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if !tensile(list, object, module).links_inited {
        init_links(list, ctx, object, module)?;
    }

    if !tensile(list, object, module).enabled {
        // All members sit idle until one is hurt; the hurt one enables.
        if body::damage_state(list, object) >= BODY_DAMAGED {
            tensile_mut(list, object, module).set_enabled(true);
            // Undo the constructor's wall.
            wall_from_footprint(list, ctx, object, false);
            // The crack sound is client audio, not kept here.
        } else {
            return Ok(30);
        }
    }

    // `getDrawable() == NULL` stops the original before any of the logic
    // below. Every object here is headless, so the port continues; the
    // model conditions are mirrored on the object for the client.

    let life = {
        let state = tensile_mut(list, object, module);
        state.life = state.life.wrapping_add(1);
        state.life
    };
    if life > 300 {
        let o = &mut list.objects[object];
        let clear =
            condition_bit("MOVING") | condition_bit("FREEFALL") | condition_bit("POST_COLLAPSE");
        o.module_conditions &= !clear;
        set_damage_state(list, ctx, object, BODY_RUBBLE as usize)?;
        // Temporarily treat this object as an obstacle.
        wall_from_footprint(list, ctx, object, true);
        return Ok(UPDATE_SLEEP_FOREVER);
    }

    if life % 30 == 29 {
        propagate_dislodgement(list, ctx, object, module)?;
    }

    // Apply physics.
    let pos = list.objects[object].position;
    let normal = ground_normal(ctx.terrain, pos[0], pos[1]);
    let steepness = 1.0 - normal[2];
    let slope_scale = 0.3 + steepness;
    let mut inertia = tensile(list, object, module).inertia;
    inertia[0] += normal[0] * slope_scale;
    inertia[1] += normal[1] * slope_scale;
    // slope's z is zero, so it adds nothing.
    inertia = inertia.map(|v| v * 0.95);
    tensile_mut(list, object, module).inertia = inertia;

    let mut new_pos = [pos[0] + inertia[0], pos[1] + inertia[1], 0.0];
    new_pos[2] = ground_height(ctx.terrain, new_pos[0], new_pos[1]);

    let radius = list.objects[object].geometry.major_radius;
    // The original dereferences the result without a null check; guard
    // the empty case instead of panicking.
    if let Some(tree) = closest_object_to_position(list, new_pos, radius, |_| Ok(true))? {
        let kind_of = &ctx.things.templates[list.objects[tree].template];
        if crate::game_logic::is_kind_of(kind_of, "SHRUBBERY") {
            // No bounce.
            topple_object(list, ctx, tree, inertia, length(inertia), 1)?;
        }
    }

    // Apply tensors.
    let links = tensile(list, object, module).links.clone();
    let lowest = tensile(list, object, module).lowest_slide_elevation;
    let mut tensor_sum = [0.0f32; 3];
    for link in links {
        let Some(other) = list.find(link.id) else {
            continue;
        };
        let other_pos = list.objects[other].position;
        let desired = [
            other_pos[0] - link.tensor[0],
            other_pos[1] - link.tensor[1],
            other_pos[2] - link.tensor[2],
        ];
        new_pos[0] = new_pos[0] * 0.93 + desired[0] * 0.07;
        new_pos[1] = new_pos[1] * 0.93 + desired[1] * 0.07;
        new_pos[2] = lowest.min(ground_height(ctx.terrain, new_pos[0], new_pos[1]));
        let mut tensor = link.tensor;
        normalize(&mut tensor);
        tensor_sum[0] += tensor[0];
        tensor_sum[1] += tensor[1];
        tensor_sum[2] += tensor[2];
    }
    // Both normalizations are computed and unused, as in the original.
    normalize(&mut tensor_sum);
    let mut inertia_normal = inertia;
    normalize(&mut inertia_normal);

    let o = &mut list.objects[object];
    o.module_conditions |= condition_bit("POST_COLLAPSE");
    if life < 200 {
        o.module_conditions |= condition_bit("MOVING");
    } else {
        o.module_conditions &= !condition_bit("MOVING");
    }
    if (pos[2] - new_pos[2]).abs() > 0.2 && life < 100 {
        o.module_conditions |= condition_bit("FREEFALL");
    } else {
        o.module_conditions &= !condition_bit("FREEFALL");
    }

    tensile_mut(list, object, module).lowest_slide_elevation = new_pos[2];
    set_position(list, ctx, object, new_pos)?;
    Ok(UPDATE_SLEEP_NONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_length_adds_x_last_as_retail_inlines_it() {
        // (z*z + y*y) + x*x rounds differently from x*x + y*y + z*z here.
        let v = [202.55f32, 33.87, 85.38];
        assert_eq!(length_x_last(v).to_bits(), 0x435e_675c);
        assert_eq!(length(v).to_bits(), 0x435e_675b);
    }
}
