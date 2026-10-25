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
use crate::minefield::bounding_circle_radius;
use crate::module::{AiState, ModuleKind, ModuleState};
use crate::object::{
    set_transform, NewObjectContext, Object, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND,
    OBJECT_STATUS_DESTROYED,
};
use crate::pathfind::destination::adjust_to_possible_destination;
use crate::terrain::ground_height;
use crate::update::{UpdateRef, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::module_data;
use iron_dunes_data::module::{ModuleData, PhysicsBehaviorModuleData};
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use std::io;

/// `OBJECT_STATUS_PARACHUTING`.
const OBJECT_STATUS_PARACHUTING: u128 = 1 << 8;
/// `OBJECT_STATUS_IS_USING_ABILITY`.
const OBJECT_STATUS_IS_USING_ABILITY: u128 = 1 << 24;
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
pub const UPDATE_EVER_RUN: u32 = 0x0008;
pub const WAS_AIRBORNE_LAST_FRAME: u32 = 0x0010;
pub const ALLOW_TO_FALL: u32 = 0x0040;
pub const HAS_PITCHROLLYAW: u32 = 0x0080;
pub const IMMUNE_TO_FALLING_DAMAGE: u32 = 0x0100;
pub const IS_IN_FREEFALL: u32 = 0x0200;
pub const IS_STUNNED: u32 = 0x0800;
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
/// half a pathfinding cell or more apart. Closer, unless using an
/// ability, each finds the nearest place it can stand
/// (`adjustToPossibleDestination`), to move there, which is not ported.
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
    if dx * dx + dy * dy >= PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F * 0.25 {
        return Ok(false);
    }
    if list.objects[object].status & OBJECT_STATUS_IS_USING_ABILITY != 0 {
        return Ok(false);
    }
    let mut safe = a;
    adjust_to_possible_destination(list, ctx, object, &mut safe)?;
    Err(unsupported(
        "an idle unit's move to a position is not ported",
    ))
}

/// `PhysicsBehavior::onCollide` with another object: none between a
/// container and what it holds, two parachuting objects, or an object
/// either ignores; none with an object without physics unless it is
/// immobile; and an AI object leaves it to its AI unless dead or
/// parachuting into something immobile. Projectiles handle their own,
/// which is not ported, nor is crushing a moving object does. Then the
/// force: between the geometries' centers (in 3D above the terrain,
/// with bounding spheres, else in 2D with bounding circles), overlapping
/// objects push apart by the overlap (at most 5), or, against something
/// immobile, bounce off it as off the ground (stopping the object; a
/// parachute's jam and falling onto it are not ported); the force is an
/// acceleration over the mass, waking physics.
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
    collide_force(list, ctx, object, module, other, other_immobile)
}

/// `GeometryInfo::getCenterPosition`: a sphere's center is its position,
/// others' are half their height above.
fn center_position(o: &Object) -> [f32; 3] {
    let mut center = o.position;
    if GEOMETRY_NAMES[o.geometry.geometry_type] != "SPHERE" {
        center[2] += o.geometry.height * 0.5;
    }
    center
}

/// `getBoundingSphereRadius`, which `calcBoundingStuff` keeps.
fn bounding_sphere_radius(geometry: &GeometryInfo) -> f32 {
    let (major, minor, half) = (
        geometry.major_radius,
        geometry.minor_radius,
        geometry.height * 0.5,
    );
    match GEOMETRY_NAMES[geometry.geometry_type] {
        "SPHERE" => major,
        "CYLINDER" => half.max(major),
        _ => (major * major + minor * minor + half * half).sqrt(),
    }
}

/// The rest of `PhysicsBehavior::onCollide`: the force of the collision.
fn collide_force(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    other: usize,
    other_immobile: bool,
) -> io::Result<()> {
    let (o, them) = (&list.objects[object], &list.objects[other]);
    let us_center = center_position(o);
    let them_center = center_position(them);
    let mut delta = [
        them_center[0] - us_center[0],
        them_center[1] - us_center[1],
        them_center[2] - us_center[2],
    ];
    let above_terrain =
        o.position[2] - ground_height(ctx.terrain, o.position[0], o.position[1]) > 0.0;
    let (us_radius, them_radius, dist_sqr) = if above_terrain {
        (
            bounding_sphere_radius(&o.geometry),
            bounding_sphere_radius(&them.geometry),
            delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2],
        )
    } else {
        delta[2] = 0.0;
        (
            bounding_circle_radius(&o.geometry),
            bounding_circle_radius(&them.geometry),
            delta[0] * delta[0] + delta[1] * delta[1],
        )
    };
    let sum = us_radius + them_radius;
    if dist_sqr > sum * sum {
        return Ok(());
    }
    let (them_id, destroyed, parachuting) = (
        them.id,
        o.status & OBJECT_STATUS_DESTROYED != 0,
        o.status & OBJECT_STATUS_PARACHUTING != 0,
    );
    let (z, vehicle) = (
        o.position[2],
        is_kind_of(&ctx.things.templates[o.template], "VEHICLE"),
    );
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    p.last_collidee = them_id;
    let mut dist = dist_sqr.sqrt();
    let overlap = sum - dist;
    if dist < 1.0 {
        dist = 1.0;
    }
    if p.flags & ALLOW_COLLIDE_FORCE == 0 {
        return Ok(());
    }
    let factor = if other_immobile && !destroyed {
        if parachuting {
            return Err(unsupported(
                "jamming a parachute out of something immobile is not ported",
            ));
        }
        let stiffness = ctx.minefield.structure_stiffness.clamp(0.01, 0.99);
        if p.vel_mag == INVALID_VEL_MAG {
            let [x, y, z] = p.vel;
            p.vel_mag = (x * x + y * y + z * z).sqrt();
        }
        // MINBOUNCESPEED, in single precision.
        let min_bounce_speed = 1.0f32 / (30.0f32 * 5.0f32);
        let mag = p.vel_mag.max(min_bounce_speed);
        let factor = -mag * p.mass * stiffness;
        if delta[2] < 0.0 && z >= ctx.body.default_structure_rubble_height {
            let structure = is_kind_of(
                &ctx.things.templates[list.objects[other].template],
                "STRUCTURE",
            );
            if structure || vehicle {
                return Err(unsupported("falling onto something immobile is not ported"));
            }
        }
        let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
            unreachable!("a physics module");
        };
        p.vel = [0.0; 3];
        p.vel_mag = INVALID_VEL_MAG;
        factor
    } else {
        -overlap.min(5.0)
    };

    let force = delta.map(|d| factor * d / dist);
    apply_force(list, ctx, object, module, force);
    Ok(())
}

/// `PhysicsBehavior::applyForce`, from outside the physics update: as an
/// acceleration over the mass (only its lateral part while motive, which
/// nothing is yet), waking the module.
pub(crate) fn apply_force(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    force: [f32; 3],
) {
    if force.iter().any(|f| f.is_nan()) {
        return;
    }
    let now = ctx.frame;
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    assert!(
        p.motive_force_expires <= now,
        "a motive object's lateral force"
    );
    let mass_inv = 1.0 / p.mass;
    for (a, f) in p.accel.iter_mut().zip(force) {
        *a += f * mass_inv;
    }
    let made = &list.objects[object];
    let phase =
        made.modules[module].update_phase(&ctx.things.templates[made.template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        now,
        UPDATE_SLEEP_NONE,
        phase,
    );
}

/// `INVALID_VEL_MAG`.
const INVALID_VEL_MAG: f32 = -1.0;
/// `DEFAULT_LATERAL_FRICTION`.
const DEFAULT_LATERAL_FRICTION: f32 = 0.15;
/// `OBJECT_STATUS_BRAKING`.
const OBJECT_STATUS_BRAKING: u128 = 1 << 15;
/// `OBJECT_STATUS_DECK_HEIGHT_OFFSET`.
const OBJECT_STATUS_DECK_HEIGHT_OFFSET: u128 = 1 << 29;
/// `DISABLED_FREEFALL`.
const DISABLED_FREEFALL: u32 = 1 << 7;

/// `applyYPRDamping`.
fn apply_ypr_damping(p: &mut Physics, factor: f32) {
    p.pitch_rate *= factor;
    p.roll_rate *= factor;
    p.yaw_rate *= factor;
    if p.pitch_rate != 0.0 || p.roll_rate != 0.0 || p.yaw_rate != 0.0 {
        p.flags |= HAS_PITCHROLLYAW;
    } else {
        p.flags &= !HAS_PITCHROLLYAW;
    }
}

/// `PhysicsBehavior::update` for an object not spinning, pushed or
/// moving across the ground: gravity pulls it, the ground stops it (or
/// keeps it, if it sticks to the ground), and the transform, its
/// rotation unchanged, is set again, which takes the orientation from
/// it (`Get_Z_Rotation`, a double `atan2` rounded to single precision).
/// It sleeps forever once at rest on the ground. Friction on a moving
/// object, spinning, a bounce that pushes back, landing, falling
/// damage, freefall and killing objects resting on the ground are not
/// ported, nor are a carrier deck's height and an object tilted to the
/// terrain's slope.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let globals = ctx.minefield;
    let now = ctx.frame;
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let Some(ModuleData::PhysicsBehavior(data)) = module_data(list, ctx, object, module) else {
        unreachable!("a physics module");
    };
    let height_above = |pos: [f32; 3]| pos[2] - ground_height(ctx.terrain, pos[0], pos[1]);
    let airborne_at_start = height_above(o.position) > 0.0;
    let held = o.disabled_mask & DISABLED_HELD != 0;
    let significantly_above = height_above(o.position) > -(3.0 * 3.0) * globals.gravity;
    let (status, layer, pos) = (o.status, o.layer, o.position);
    let rotation = o
        .rotation
        .unwrap_or_else(|| crate::art::orientation_rotation(o.orientation));
    let stick_to_slope = is_kind_of(thing, "STICK_TO_TERRAIN_SLOPE");
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    if p.flags & UPDATE_EVER_RUN == 0 {
        set_flag(p, WAS_AIRBORNE_LAST_FRAME, airborne_at_start);
    }
    p.prev_accel = p.accel;
    let mut new_pos = pos;
    if !held {
        if stick_to_slope {
            return Err(unsupported(
                "an object tilted to the terrain's slope moving with physics is not ported",
            ));
        }
        p.accel[2] += globals.gravity;
        // applyFrictionalForces: the deck height offset never applies yet.
        if status & OBJECT_STATUS_DECK_HEIGHT_OFFSET != 0 {
            return Err(unsupported("a carrier deck's height is not ported"));
        }
        if p.flags & APPLY_FRICTION2D_WHEN_AIRBORNE != 0 || !significantly_above {
            apply_ypr_damping(p, 1.0 - DEFAULT_LATERAL_FRICTION);
            if p.vel[0] != 0.0 || p.vel[1] != 0.0 {
                return Err(unsupported("friction on a moving object is not ported"));
            }
        } else {
            let aerodynamics = -data.aerodynamic_friction;
            for i in 0..3 {
                p.accel[i] += p.vel[i] * aerodynamics;
            }
            apply_ypr_damping(p, 1.0 + aerodynamics);
        }
        for i in 0..3 {
            p.vel[i] += p.accel[i];
            if p.vel[i].abs() < 0.001 {
                p.vel[i] = 0.0;
            }
        }
        p.vel_mag = INVALID_VEL_MAG;
        let old_z = pos[2];
        // Braking keeps x and y, which no velocity moves yet.
        if status & OBJECT_STATUS_BRAKING == 0 {
            new_pos[0] += p.vel[0];
            new_pos[1] += p.vel[1];
        }
        new_pos[2] += p.vel[2];
        if p.flags & IS_STUNNED != 0 {
            return Err(unsupported("a stunned object's physics is not ported"));
        }
        if p.flags & HAS_PITCHROLLYAW != 0 {
            return Err(unsupported("a spinning object's physics is not ported"));
        }
        if layer != LAYER_GROUND {
            return Err(unsupported("physics on a bridge layer is not ported"));
        }
        let ground_z = ground_height(ctx.terrain, new_pos[0], new_pos[1]);
        // handleBounce: the angles it sets are replaced by the transform
        // below unless the bounce pushes back.
        if p.flags & ALLOW_BOUNCE != 0 && new_pos[2] <= ground_z {
            let stiffness = globals.ground_stiffness.clamp(0.01, 0.99);
            let vz = p.vel[2];
            let desired_accel_z = if old_z > ground_z && vz < 0.0 {
                vz.abs() * stiffness
            } else {
                0.0
            };
            apply_ypr_damping(p, 0.7);
            if p.mass * desired_accel_z > 0.0 {
                return Err(unsupported("a bounce off the ground is not ported"));
            }
            set_flag(p, ALLOW_BOUNCE, data.allow_bouncing);
        }
        if new_pos[2] <= ground_z {
            let dz = ground_z - new_pos[2];
            p.vel[2] += dz;
            if p.vel[2] > 0.0 {
                p.vel[2] = 0.0;
            }
            p.vel_mag = INVALID_VEL_MAG;
            new_pos[2] = ground_z;
            p.flags &= !ALLOW_TO_FALL;
        } else if p.flags & IS_IN_FREEFALL != 0 {
            return Err(unsupported("freefall is not ported"));
        } else if p.flags & STICK_TO_GROUND != 0 && p.flags & ALLOW_TO_FALL == 0 {
            new_pos[2] = ground_z;
        }
    }
    p.accel = [0.0; 3];
    p.previous_overlap = p.current_overlap;
    p.current_overlap = INVALID_ID;
    let airborne_at_end = height_above(if held { pos } else { new_pos }) > 0.0;
    if p.flags & WAS_AIRBORNE_LAST_FRAME != 0
        && !airborne_at_end
        && p.flags & IMMUNE_TO_FALLING_DAMAGE == 0
    {
        return Err(unsupported("landing on the ground is not ported"));
    }
    if !airborne_at_end {
        p.flags &= !IS_IN_FREEFALL;
    }
    let small = p.vel.iter().all(|v| v.abs() < 0.01);
    if data.kill_when_resting_on_ground && !airborne_at_end && small {
        return Err(unsupported(
            "killing an object resting on the ground is not ported",
        ));
    }
    p.flags |= UPDATE_EVER_RUN;
    set_flag(p, WAS_AIRBORNE_LAST_FRAME, airborne_at_end);
    // calcSleepTime (SLEEPY_PHYSICS).
    let asleep = p.vel == [0.0; 3]
        && p.flags & HAS_PITCHROLLYAW == 0
        && p.motive_force_expires <= now
        && layer == LAYER_GROUND
        && !airborne_at_end
        && p.previous_overlap == INVALID_ID;
    if !held {
        // setTransformMatrix with the rotation it had.
        let (c, s) = (rotation[0][0], rotation[1][0]);
        list.objects[object].rotation = Some(rotation);
        let angle = (f64::from(s).atan2(f64::from(c))) as f32;
        set_transform(list, ctx, object, new_pos, angle)?;
    }
    let o = &list.objects[object];
    if !airborne_at_end && o.disabled_mask & DISABLED_FREEFALL != 0 {
        return Err(unsupported("ending freefall is not ported"));
    }
    Ok(if asleep {
        UPDATE_SLEEP_FOREVER
    } else {
        UPDATE_SLEEP_NONE
    })
}

fn set_flag(p: &mut Physics, flag: u32, on: bool) {
    if on {
        p.flags |= flag;
    } else {
        p.flags &= !flag;
    }
}
