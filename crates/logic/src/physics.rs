// Based on EA's PhysicsUpdate.cpp, AIUpdate.cpp, Locomotor.cpp and
// AIPathfind.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PhysicsBehavior`: its constructor's state, and its collisions as far
//! as an object at rest takes them. An AI object leaves collisions to its
//! AI, which ignores them unless both objects move on the ground; what it
//! does then, and the force a collision applies, are not ported.
use crate::game_logic::is_kind_of;
use crate::locomotor::surface;
use crate::module::{AiState, ModuleKind, ModuleState};
use crate::object::{NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use iron_dunes_data::module::PhysicsBehaviorModuleData;
use std::io;

/// `OBJECT_STATUS_PARACHUTING`.
const OBJECT_STATUS_PARACHUTING: u128 = 1 << 8;
/// `DISABLED_UNMANNED` and `DISABLED_HELD`.
pub(crate) const DISABLED_UNMANNED: u32 = 1 << 5;
const DISABLED_HELD: u32 = 1 << 3;

/// `PATHFIND_CELL_SIZE_F`.
const PATHFIND_CELL_SIZE_F: f32 = 10.0;

/// `PhysicsFlagsType`: `STICK_TO_GROUND`, `ALLOW_BOUNCE`,
/// `APPLY_FRICTION2D_WHEN_AIRBORNE` and `ALLOW_COLLIDE_FORCE`.
pub const STICK_TO_GROUND: u32 = 0x0001;
pub const ALLOW_BOUNCE: u32 = 0x0002;
pub const APPLY_FRICTION2D_WHEN_AIRBORNE: u32 = 0x0004;
pub const ALLOW_COLLIDE_FORCE: u32 = 0x0020;

/// The modules with a `ProjectileUpdateInterface`.
const PROJECTILE_MODULES: [&[u8]; 3] = [
    b"DumbProjectileBehavior",
    b"MissileAIUpdate",
    b"NeutronMissileUpdate",
];

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

/// `PhysicsBehavior`, as its constructor leaves it.
#[derive(Debug, Clone, PartialEq)]
pub struct Physics {
    pub accel: [f32; 3],
    pub prev_accel: [f32; 3],
    pub vel: [f32; 3],
    pub vel_mag: f32,
    pub yaw_rate: f32,
    pub roll_rate: f32,
    pub pitch_rate: f32,
    pub mass: f32,
    pub motive_force_expires: u32,
    /// `PhysicsFlagsType` bits.
    pub flags: u32,
    pub extra_bounciness: f32,
    pub extra_friction: f32,
    pub current_overlap: ObjectId,
    pub previous_overlap: ObjectId,
    pub last_collidee: ObjectId,
    pub ignore_collisions_with: ObjectId,
}

impl Physics {
    /// The constructor: at rest, with the data's mass, bouncing and
    /// collide force. Physics is not sleepy, so it sets no wake frame.
    pub fn new(data: &PhysicsBehaviorModuleData) -> Self {
        let mut flags = 0;
        if data.allow_bouncing {
            flags |= ALLOW_BOUNCE;
        }
        if data.allow_collide_force {
            flags |= ALLOW_COLLIDE_FORCE;
        }
        Self {
            accel: [0.0; 3],
            prev_accel: [0.0; 3],
            vel: [0.0; 3],
            vel_mag: 0.0,
            yaw_rate: 0.0,
            roll_rate: 0.0,
            pitch_rate: 0.0,
            mass: data.mass,
            motive_force_expires: 0,
            flags,
            extra_bounciness: 0.0,
            extra_friction: 0.0,
            current_overlap: INVALID_ID,
            previous_overlap: INVALID_ID,
            last_collidee: INVALID_ID,
            ignore_collisions_with: INVALID_ID,
        }
    }

    /// `isIgnoringCollisionsWith`.
    pub fn is_ignoring_collisions_with(&self, id: ObjectId) -> bool {
        id != INVALID_ID && id == self.ignore_collisions_with
    }
}

/// The index of the object's `PhysicsBehavior` module.
pub(crate) fn physics_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules.iter().position(|m| match (&m.kind, &m.state) {
        (ModuleKind::Behavior(i), ModuleState::Physics(_)) => {
            nuggets[*i].name == b"PhysicsBehavior"
        }
        _ => false,
    })
}

/// `Object::getPhysics`: the module named `PhysicsBehavior`.
pub(crate) fn physics<'a>(
    list: &'a ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<&'a Physics> {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules.iter().find_map(|m| match (&m.kind, &m.state) {
        (ModuleKind::Behavior(i), ModuleState::Physics(p))
            if nuggets[*i].name == b"PhysicsBehavior" =>
        {
            Some(p.as_ref())
        }
        _ => None,
    })
}

/// `Object::getAI`.
fn ai(list: &ObjectList, object: usize) -> Option<&AiState> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ai(ai) => Some(ai.as_ref()),
            _ => None,
        })
}

/// `AIUpdateInterface::isDoingGroundMovement`: not for an air-only set,
/// no current locomotor or one that flies, or a held object. Where the
/// pathfinder's cells, which pick the current locomotor, are unknown,
/// the answer is given only when it does not depend on it: no
/// locomotors, all of them able to fly, or none able to fly and one
/// for the ground.
pub(crate) fn is_doing_ground_movement(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    ai: &AiState,
) -> io::Result<bool> {
    let o = &list.objects[object];
    let template = &ctx.things.templates[o.template];
    if o.disabled_mask & DISABLED_UNMANNED != 0 && is_kind_of(template, "PRODUCED_AT_HELIPAD") {
        return Ok(true);
    }
    let air = surface("AIR");
    if ai.locomotor_set.valid_surfaces == air {
        return Ok(false);
    }
    let legal = |l: &crate::locomotor::Locomotor| {
        ctx.locomotors
            .templates
            .get(&l.template)
            .map_or(0, |t| t.surfaces)
    };
    let held = o.disabled_mask & DISABLED_HELD != 0;
    // Physics' ALLOW_TO_FALL is never set as a game starts.
    if ai.current_locomotor_known {
        let current = ai
            .current_locomotor
            .map(|i| &ai.locomotor_set.locomotors[i]);
        return Ok(current.is_some_and(|l| legal(l) & air == 0) && !held);
    }
    let surfaces: Vec<u32> = ai.locomotor_set.locomotors.iter().map(legal).collect();
    if surfaces.is_empty() || surfaces.iter().all(|&s| s & air != 0) {
        return Ok(false);
    }
    let ground = surface("GROUND");
    if !(surfaces.iter().all(|&s| s & air == 0) && surfaces.iter().any(|&s| s & ground != 0)) {
        return Err(unsupported(
            "the current locomotor, which the pathfinder's cells pick, is not known",
        ));
    }
    Ok(!held)
}

/// `AIUpdateInterface::processCollision`: whether physics should push
/// the object. Units that cannot path through others start collision
/// checks at once; one whose fellow has no AI, or either of which is
/// not moving on the ground, ignores the collision, as do two idle units
/// half a pathfinding cell or more apart.
fn process_collision(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    let (Some(me), Some(them)) = (ai(list, object), ai(list, other)) else {
        return Ok(false);
    };
    if !is_doing_ground_movement(list, ctx, object, me)?
        || !is_doing_ground_movement(list, ctx, other, them)?
    {
        return Ok(false);
    }
    // Both are idle as a game starts, so neither is moving or dead; two
    // on top of each other are moved apart, through the pathfinder.
    if me.machine.is_none() || them.machine.is_none() {
        return Err(unsupported("an AI without its state machine"));
    }
    let (a, b) = (list.objects[object].position, list.objects[other].position);
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    if dx * dx + dy * dy < PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F * 0.25 {
        return Err(unsupported(
            "moving idle units off each other, through the pathfinder, is not ported",
        ));
    }
    Ok(false)
}

/// `PhysicsBehavior::onCollide` with another object: none between a
/// container and what it holds, two parachuting objects, or an object
/// either ignores; none with an object without physics unless it is
/// immobile; and an AI object leaves it to its AI unless dead or
/// parachuting into something immobile. Projectiles handle their own,
/// which is not ported, nor is crushing a moving object does, nor the
/// force a collision applies.
pub(crate) fn on_collide(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    other: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    let template = &ctx.things.templates[o.template];
    let nuggets = &template.behavior_modules;
    let projectile = is_kind_of(template, "PROJECTILE")
        && o.modules.iter().any(|m| match m.kind {
            ModuleKind::Behavior(i) => PROJECTILE_MODULES.contains(&nuggets[i].name.as_slice()),
            _ => false,
        });
    if projectile {
        return Err(unsupported("a projectile's collisions are not ported"));
    }
    let them = &list.objects[other];
    if them.contained_by == Some(object) || o.contained_by == Some(other) {
        return Ok(());
    }
    if o.status & them.status & OBJECT_STATUS_PARACHUTING != 0 {
        return Ok(());
    }
    // The AI modules' ignored obstacle is never set as a game starts.
    let ModuleState::Physics(me) = &o.modules[module].state else {
        unreachable!("a physics module");
    };
    if me.is_ignoring_collisions_with(them.id) {
        return Ok(());
    }
    let other_immobile = is_kind_of(&ctx.things.templates[them.template], "IMMOBILE");
    match physics(list, ctx, other) {
        Some(p) if p.is_ignoring_collisions_with(o.id) => return Ok(()),
        None if !other_immobile => return Ok(()),
        _ => {}
    }
    // checkForOverlapCollision: nothing at rest crushes anything.
    if me.vel.iter().any(|v| v.abs() >= 0.01) {
        return Err(unsupported("crushing by a moving object is not ported"));
    }
    if ai(list, object).is_some() {
        let falling = o.effectively_dead || o.status & OBJECT_STATUS_PARACHUTING != 0;
        if !(falling && other_immobile) && !process_collision(list, ctx, object, other)? {
            return Ok(());
        }
    }
    Err(unsupported(
        "the force of a physics collision is not ported",
    ))
}
