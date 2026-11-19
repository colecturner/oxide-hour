// Based on EA's PhysicsUpdate.cpp, AIUpdate.cpp, Locomotor.cpp and
// AIPathfind.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PhysicsBehavior`: its constructor's state, its collisions and the
//! force they apply. An AI object leaves collisions to its AI, which
//! ignores them unless both objects move on the ground; `process_collision`
//! is that question. A collision pushes overlapping geometries apart,
//! bounces an object off an immobile one, jams a parachute out of it, or
//! crashes a vehicle falling onto a structure.
use crate::ai::moving::{ai_move_to_position, point_on_path};
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{AiState, LocomotorGoalType, ModuleKind, ModuleState, LOCOMOTORSET_TAXIING};
use crate::module::{AiStateId, CommandSource};
use crate::object::{
    set_transform, NewObjectContext, Object, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND,
    NO_FORMATION_ID, OBJECT_STATUS_DESTROYED,
};
use crate::pathfind::ai_module;
use crate::pathfind::destination::{
    adjust_to_possible_destination, can_crush, can_crush_or_squish,
};
use crate::update::{UpdateRef, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::module_data;
use iron_dunes_core::fast_math::{x87_round_to_f32, x87_sin_cos_dd, X87Dd, X87SinCosExt};
use iron_dunes_data::module::{ModuleData, PhysicsBehaviorModuleData};
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use iron_dunes_data::weapon::WeaponTemplate;
use std::io;

/// `OBJECT_STATUS_PARACHUTING`.
const OBJECT_STATUS_PARACHUTING: u128 = 1 << 8;
pub(crate) const OBJECT_STATUS_REPULSOR: u128 = 1 << 9;
/// `Locomotor`'s `MOVING_BACKWARDS` flag.
const MOVING_BACKWARDS: u32 = 1 << 7;
/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: u32 = 30;
/// `STUN_RELIEF_EPSILON`.
const STUN_RELIEF_EPSILON: f32 = 0.5;
/// `OBJECT_STATUS_IS_USING_ABILITY`.
const OBJECT_STATUS_IS_USING_ABILITY: u128 = 1 << 24;
/// `DISABLED_UNMANNED` and `DISABLED_HELD`.
pub(crate) const DISABLED_UNMANNED: u32 = 1 << 5;
/// The `DisabledType` index of `DISABLED_UNMANNED` (`clearDisabled` takes
/// the type, not its bit).
const DISABLED_UNMANNED_INDEX: usize = 5;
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
pub(crate) const PROJECTILE_MODULES: [&[u8]; 3] = [
    b"DumbProjectileBehavior",
    b"MissileAIUpdate",
    b"NeutronMissileUpdate",
];

/// Whether the object has a `ParachuteContain` module.
fn is_parachute(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    o.modules.iter().any(|m| match m.kind {
        ModuleKind::Behavior(i) => thing.behavior_modules[i].name == b"ParachuteContain",
        ModuleKind::Helper(_) => false,
    })
}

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
    /// `m_turning`, a `PhysicsTurningType`.
    pub turning: i8,
}

impl Physics {
    /// The constructor: at rest, with the data's mass, bouncing and
    /// collide force. The module wakes next frame in its own (physics)
    /// phase; `Module::behavior` sets that wake frame.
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
            turning: 0,
        }
    }

    /// `isIgnoringCollisionsWith`.
    pub fn is_ignoring_collisions_with(&self, id: ObjectId) -> bool {
        id != INVALID_ID && id == self.ignore_collisions_with
    }
}

/// `PhysicsBehavior::setStunned`: the flag only. Its callers and `update`
/// change the `STUNNED_FLAILING` and `STUNNED` model conditions.
pub fn set_stunned(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    stunned: bool,
) {
    if let Some(module) = physics_module(list, ctx, object) {
        let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
            unreachable!("a physics module");
        };
        set_flag(p, IS_STUNNED, stunned);
    }
}

/// A `DamageInfo`'s shock wave: `m_shockWaveVector`, `m_shockWaveAmount`,
/// `m_shockWaveRadius` and `m_shockWaveTaperOff`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shockwave {
    pub vector: [f32; 3],
    pub amount: f32,
    pub radius: f32,
    pub taper_off: f32,
}

/// `WeaponTemplate::dealDamageInternal`'s shock wave: the vector from the
/// source to the victim (up when that is zero), taken before the damage is
/// dealt, with the weapon's amount, radius and taper. A victim the damage
/// kills may be moved by its death (a slow death's fling lifts it) before
/// `Object::attemptDamage` gets to the shock wave, which still uses this
/// vector. `None` for a weapon with no shock wave amount.
pub(crate) fn shockwave_vector(
    list: &ObjectList,
    source: Option<usize>,
    victim: usize,
    template: &WeaponTemplate,
) -> Option<Shockwave> {
    if template.shock_wave_amount <= 0.0 {
        return None;
    }
    let victim_pos = list.objects[victim].position;
    let mut vector = match source {
        Some(source) => {
            let from = list.objects[source].position;
            [
                victim_pos[0] - from[0],
                victim_pos[1] - from[1],
                victim_pos[2] - from[2],
            ]
        }
        None => [0.0; 3],
    };
    if vector.iter().all(|v| v.abs() < f32::EPSILON) {
        vector[2] = 1.0;
    }
    Some(Shockwave {
        vector,
        amount: template.shock_wave_amount,
        radius: template.shock_wave_radius,
        taper_off: template.shock_wave_taper_off,
    })
}

/// `Object::attemptDamage`'s shock wave, after the body has taken the
/// damage: a weapon with a positive amount and radius pushes a grounded,
/// non-projectile object that has physics along the vector taken before
/// the damage ([`shockwave_vector`]), tapered by its distance inside the
/// radius, spins it randomly, and stuns it. A hive's slave given the
/// hive's damage takes the hive's shock wave, vector included.
pub(crate) fn apply_shockwave(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    shockwave: Option<Shockwave>,
    victim: usize,
) {
    let Some(Shockwave {
        vector,
        amount,
        radius,
        taper_off,
    }) = shockwave
    else {
        return;
    };
    if amount <= 0.0 || radius <= 0.0 {
        return;
    }
    let Some(module) = physics_module(list, ctx, victim) else {
        return;
    };
    if list.objects[victim].status & status_bit!("AIRBORNE_TARGET") != 0
        || kind_of!(
            &ctx.things.templates[list.objects[victim].template],
            "PROJECTILE"
        )
    {
        return;
    }
    let scalar = (vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]).sqrt();
    let distance = (scalar / radius).min(1.0);
    let taper = distance * (1.0 - taper_off);
    let magnitude = amount * (1.0 - taper);
    // `Coord3D::normalize` then `scale`, as retail inlines them
    // (0x5282e9-0x52837b): each component is divided by the length and the
    // quotient multiplied by the magnitude. The upward force is the
    // length of that, summed `(z² + y²) + x²`.
    let direction = if scalar == 0.0 {
        vector
    } else {
        [vector[0] / scalar, vector[1] / scalar, vector[2] / scalar]
    };
    let mut force = [
        magnitude * direction[0],
        direction[1] * magnitude,
        magnitude * direction[2],
    ];
    force[2] = ((force[2] * force[2] + force[1] * force[1]) + force[0] * force[0]).sqrt();
    let Some(ModuleData::PhysicsBehavior(data)) = module_data(list, ctx, victim, module) else {
        unreachable!("a physics module");
    };
    let resistance = 1.0 - data.shock_resistance.clamp(0.0, 1.0);
    apply_force(
        list,
        ctx,
        victim,
        module,
        [
            force[0] * resistance,
            force[1] * resistance,
            force[2] * resistance,
        ],
    );
    apply_random_rotation(list, ctx, victim, module);
    set_stunned(list, ctx, victim, true);
    // `setModelConditionState(MODELCONDITION_STUNNED_FLAILING)`
    // (`ea-Object.cpp:1858`): a contain's `monitorConditionChanges` sees it.
    list.objects[victim].module_conditions |= crate::art::condition_bit("STUNNED_FLAILING");
}

/// `PhysicsBehavior::applyRandomRotation`: unless it sticks to the ground,
/// it may bounce and its yaw, pitch and roll rates move by the module's
/// shock maximum times a float logic random in -1 to 1.
fn apply_random_rotation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let Some(ModuleData::PhysicsBehavior(data)) = module_data(list, ctx, object, module) else {
        unreachable!("a physics module");
    };
    let (yaw, pitch, roll) = (
        data.shock_max_yaw,
        data.shock_max_pitch,
        data.shock_max_roll,
    );
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    if p.flags & STICK_TO_GROUND != 0 {
        return;
    }
    set_flag(p, ALLOW_BOUNCE, true);
    // `GameLogicRandomValue(-1.0f, 1.0f)` is the integer entry point
    // (`LogicRandomValue.h:42`): the float literals truncate to -1 and 1,
    // so each modifier is a whole step.
    p.yaw_rate += yaw * ctx.random.inclusive_i32(-1, 1) as f32;
    p.pitch_rate += pitch * ctx.random.inclusive_i32(-1, 1) as f32;
    p.roll_rate += roll * ctx.random.inclusive_i32(-1, 1) as f32;
    crate::body::wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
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

/// The AI module's state, mutably.
fn ai_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut AiState {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

/// `AIUpdateInterface::isDoingGroundMovement`: not for an air-only set,
/// no current locomotor or one that flies, or a held object. Where the
/// pathfinder's cells, which pick the current locomotor, are unknown,
/// the answer is given only when it does not depend on it: no
/// locomotors, all of them able to fly, or none able to fly and one for
/// the ground (the fallback every cell finds). A water-only set can be
/// left with no current locomotor on a cell it does not match, so an
/// unknown current answers false there; a set mixing air and non-air
/// locomotors still needs the pathfinder's choice.
pub fn is_doing_ground_movement(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    ai: &AiState,
) -> io::Result<bool> {
    // JetAIUpdate::isDoingGroundMovement: never, even taxiing.
    if ai.jet.is_some() {
        return Ok(false);
    }
    let o = &list.objects[object];
    let template = &ctx.things.templates[o.template];
    if o.disabled_mask & DISABLED_UNMANNED != 0 && kind_of!(template, "PRODUCED_AT_HELIPAD") {
        return Ok(true);
    }
    let air = surface!("AIR");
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
    // Airborne and allowed to fall, it is probably in midair by accident.
    let [x, y, z] = o.position;
    let falling =
        z - crate::ai::clipped_layer_height(&list.bridges, &list.pathfinder, ctx, x, y, o.layer)?
            > 0.0
            && physics(list, ctx, object).is_some_and(|p| p.flags & ALLOW_TO_FALL != 0);
    if ai.current_locomotor_known {
        let current = ai
            .current_locomotor
            .map(|i| &ai.locomotor_set.locomotors[i]);
        return Ok(current.is_some_and(|l| legal(l) & air == 0) && !held && !falling);
    }
    let surfaces: Vec<u32> = ai.locomotor_set.locomotors.iter().map(legal).collect();
    if surfaces.is_empty() || surfaces.iter().all(|&s| s & air != 0) {
        return Ok(false);
    }
    // A set mixing air and non-air locomotors answers this way or that
    // depending on the cell, which the pathfinder has not classified.
    if surfaces.iter().any(|&s| s & air != 0) {
        return Err(unsupported(
            "the current locomotor, which the pathfinder's cells pick, is not known",
        ));
    }
    // Every possible current locomotor is a non-air one, but only a
    // ground locomotor is the fallback for a cell none of them matches:
    // without one, the cell can be left with no locomotor at all, which
    // is not ground movement.
    let ground = surface!("GROUND");
    if surfaces.iter().any(|&s| s & ground != 0) {
        return Ok(!held && !falling);
    }
    Ok(false)
}

/// `Thing::getUnitDirectionVector2D`: the x87 `fcos`/`fsin` pair
/// (`reference/ea-Thing.cpp:100-112`, `reference/ea-wwmath.h:345-380`).
pub fn unit_direction_2d(o: &Object) -> [f32; 2] {
    let (sin, cos) = crate::art::sin_cos_x87(o.orientation);
    [cos, sin]
}

/// `PartitionManager::getRelativeAngle2D`: the angle from the object's
/// facing to a point, positive to its left.
pub(crate) fn relative_angle_2d(o: &Object, pos: [f32; 3]) -> f32 {
    let mut v = [pos[0] - o.position[0], pos[1] - o.position[1]];
    let dist = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if dist == 0.0 {
        return 0.0;
    }
    let dir = unit_direction_2d(o);
    let inv = 1.0 / dist;
    v = [v[0] * inv, v[1] * inv];
    let c = (dir[0] * v[0] + dir[1] * v[1]).clamp(-1.0, 1.0);
    let value = iron_dunes_core::fast_math::x87_acos(c);
    if dir[0] * v[1] - dir[1] * v[0] < 0.0 {
        -value
    } else {
        value
    }
}

/// `AIUpdateInterface::hasHigherPathPriority`: dozers first, then
/// vehicles over infantry; otherwise the one ahead along their combined
/// direction (facing apart, or exactly level, the lower ID).
fn has_higher_path_priority(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> bool {
    let (o, them) = (&list.objects[object], &list.objects[other]);
    let kind = |x: &Object, name| is_kind_of(&ctx.things.templates[x.template], name);
    if kind(o, "DOZER") != kind(them, "DOZER") {
        return kind(o, "DOZER");
    }
    if kind(o, "VEHICLE") && kind(them, "INFANTRY") {
        return true;
    }
    if kind(o, "INFANTRY") && kind(them, "VEHICLE") {
        return false;
    }
    let (ours, theirs) = (unit_direction_2d(o), unit_direction_2d(them));
    if ours[0] * theirs[0] + ours[1] * theirs[1] <= 0.0 {
        return o.id < them.id;
    }
    let combined = [ours[0] + theirs[0], ours[1] + theirs[1]];
    let to_other = [
        them.position[0] - o.position[0],
        them.position[1] - o.position[1],
    ];
    let dot = combined[0] * to_other[0] + combined[1] * to_other[1];
    if dot > 0.0 {
        return false;
    }
    if dot < 0.0 {
        return true;
    }
    o.id < them.id
}

/// `AIUpdateInterface::calculateMaxBlockedSpeed`: the speed at which the
/// unit would not run into the other, from how fast the other moves away
/// (none for one running into it), over how fast the unit closes; the
/// current cap if the other has no physics, or the unit is not closing.
/// A unit closing on one of its own formation keeps to 55% of that.
fn calculate_max_blocked_speed(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> f32 {
    let (o, t) = (&list.objects[object], &list.objects[other]);
    let cap = ai(list, object).expect("an AI").cur_max_blocked_speed;
    let (ours, theirs) = (unit_direction_2d(o), unit_direction_2d(t));
    let mut to_other = [t.position[0] - o.position[0], t.position[1] - o.position[1]];
    // Coord2D::normalize leaves a zero vector alone.
    let len = (to_other[0] * to_other[0] + to_other[1] * to_other[1]).sqrt();
    if len != 0.0 {
        to_other = [to_other[0] / len, to_other[1] / len];
    }
    let dot = to_other[0] * theirs[0] + to_other[1] * theirs[1];
    if dot < 0.0 {
        return 0.0;
    }
    let Some(p) = physics(list, ctx, other) else {
        return cap;
    };
    let away = (p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1]).sqrt() * dot;
    let closing = to_other[0] * ours[0] + to_other[1] * ours[1];
    if closing <= 0.0 {
        return cap;
    }
    let same_formation = t.formation_id != NO_FORMATION_ID && o.formation_id == t.formation_id;
    max_blocked_speed(away, closing, same_formation, cap)
}

/// The tail of `calculateMaxBlockedSpeed`: the speed the other moves away
/// over the speed the unit closes, 55% of it behind one of its own
/// formation ("don't let formations crowd each other"), within the cap.
fn max_blocked_speed(away: f32, closing: f32, same_formation: bool, cap: f32) -> f32 {
    let mut max_speed = away / closing;
    if same_formation {
        max_speed *= 0.55;
    }
    if max_speed > cap {
        return cap;
    }
    max_speed
}

/// `AIUpdateInterface::blockedBy`: whether a moving unit is blocked by
/// another. Not near its goal (within a cell of the machine's goal
/// position, with a goal cell); not by what it can crush, by one not
/// moving on the ground, or while backing up. Infantry crossing other
/// infantry pass through. Two on the same spot leave it to their path
/// priority; long blocked, those not facing the same way pass. Then the
/// angle decides: one behind it does not block, nor one off to the side
/// (beyond 45 degrees, or 33.75 when still) unless it moves toward the
/// unit facing the same way and they are closing, when path priority
/// decides. Nothing is dead yet.
fn blocked_by(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
    let (me, them) = (
        ai(list, object).expect("an AI"),
        ai(list, other).expect("an AI"),
    );
    let o = &list.objects[object];
    let goal = me.machine.as_ref().expect("a machine").goal_position;
    let pos = o.position;
    let cell = me.pathfind_goal_cell;
    if cell[0] > 0
        && cell[1] > 0
        && (goal[0] - pos[0]).abs() < PATHFIND_CELL_SIZE_F
        && (goal[1] - pos[1]).abs() < PATHFIND_CELL_SIZE_F
    {
        return Ok(false);
    }
    if can_crush_or_squish(list, ctx, object, other) {
        return Ok(false);
    }
    if !is_doing_ground_movement(list, ctx, other, them)? {
        return Ok(false);
    }
    let backwards = me
        .current_locomotor
        .is_some_and(|i| me.locomotor_set.locomotors[i].flags & MOVING_BACKWARDS != 0);
    if backwards {
        return Ok(false);
    }
    let other_moving = ai(list, other).expect("an AI").locomotor_goal != LocomotorGoalType::None;
    let t = &list.objects[other];
    let other_pos = t.position;
    let (mut dx, mut dy) = (pos[0] - other_pos[0], pos[1] - other_pos[1]);
    let cur_d_sqr = dx * dx + dy * dy;
    let (ours, theirs) = (unit_direction_2d(o), unit_direction_2d(t));
    let dot = ours[0] * theirs[0] + ours[1] * theirs[1];
    let kind = |x: &Object, name| is_kind_of(&ctx.things.templates[x.template], name);
    // The retail build defines INFANTRY_MOVES_THROUGH_INFANTRY: infantry
    // never impedes infantry.  The collision oracle logs the infantry pair
    // and returns blocked 0 without reaching the crossing dot test in all
    // three replays (18-13-02 844, 05-01-50 931, 00-31-22 1351).
    if kind(o, "INFANTRY") && kind(t, "INFANTRY") {
        return Ok(false);
    }
    if cur_d_sqr < PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F * 0.0001 {
        return Ok(has_higher_path_priority(list, ctx, object, other));
    }
    if me.blocked_frames > LOGICFRAMES_PER_SECOND && dot <= 0.0 {
        return Ok(false);
    }
    let collision_angle = relative_angle_2d(o, other_pos);
    let other_angle = relative_angle_2d(t, pos);
    let mut angle_limit = FRAC_PI_4;
    if !(-FRAC_PI_2..=FRAC_PI_2).contains(&collision_angle) {
        return Ok(false);
    }
    if !other_moving {
        angle_limit *= 0.75;
    }
    if collision_angle > angle_limit || collision_angle < -angle_limit {
        if dot <= 0.0 {
            return Ok(false);
        }
        if other_moving && (other_angle > angle_limit || other_angle < -angle_limit) {
            dx += ours[0] - theirs[0];
            dy += ours[1] - theirs[1];
            if cur_d_sqr <= dx * dx + dy * dy || has_higher_path_priority(list, ctx, object, other)
            {
                return Ok(false);
            }
        } else {
            return Ok(false);
        }
    }
    // `blockedBy` ends with the other's AI dead state: a dead unit does not
    // block a living one.
    Ok(!ai(list, other).expect("an AI").is_ai_dead)
}

/// `AIUpdateInterface::needToRotate`: a unit waiting for its path will
/// need to turn, and a wanderer never does; otherwise one more than six
/// degrees off the point on its path that it heads for does.
fn need_to_rotate(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let state = ai_mut(list, object, module);
    if state.waiting_for_path {
        return Ok(true);
    }
    let wanders = state.current_locomotor.is_some_and(|current| {
        let key = &state.locomotor_set.locomotors[current].template;
        ctx.locomotors.templates[key].wander_width_factor > 0.0
    });
    if wanders {
        return Ok(false);
    }
    let mut delta_angle = 0.0;
    if state.path.is_some() {
        crate::logic_crc::with_crc_debug(|debug| {
            if let Some(debug) = debug {
                debug.log(format!(
                    "AIUpdateInterface::needToRotate() - calling computePointOnPath() for object {}",
                    list.objects[object].id
                ));
            }
        });
        let info = point_on_path(list, ctx, object, module)?;
        delta_angle = relative_angle_2d(&list.objects[object], info.pos_on_path);
    }
    Ok(delta_angle.abs() > std::f32::consts::PI / 30.0)
}

/// `AIUpdateInterface::processCollision`: whether physics should push
/// the object. A unit ignoring collisions for a while, or pathing
/// through others, is not pushed; one whose fellow has no AI, or either of which is
/// not moving on the ground, ignores the collision. A moving unit that
/// is blocked marks it and, unless its fellow too moves and waits for a
/// path, caps its speed; a vehicle tells infantry not moving away from
/// it already to move out of its way. A unit that needs to turn
/// ([`need_to_rotate`]) counts a single blocked frame; one facing the
/// right way is stuck against a fellow at rest, waits on a moving one
/// it does not block, and when deadlocked the one without path priority
/// moves out of the other's way. Two
/// units at rest half a pathfinding cell or more apart ignore each
/// other; closer, unless the unit is busy (`AI_BUSY`) or using an
/// ability, each that is idle moves to the nearest place it can stand
/// (`adjustToPossibleDestination`).
fn process_collision(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    let (Some(me), Some(them)) = (ai(list, object), ai(list, other)) else {
        return Ok(false);
    };
    if me.ignore_collisions_until > ctx.frame || me.can_path_through_units {
        return Ok(false);
    }
    if me.machine.is_none() || them.machine.is_none() {
        return Err(unsupported("an AI without its state machine"));
    }
    let (self_moving, other_moving) = (me.is_moving(), them.is_moving());
    if !is_doing_ground_movement(list, ctx, object, me)?
        || !is_doing_ground_movement(list, ctx, other, them)?
    {
        return Ok(false);
    }
    if self_moving {
        if !blocked_by(list, ctx, object, other)? {
            return Ok(false);
        }
        let kind = |list: &ObjectList, x: usize, name| {
            is_kind_of(&ctx.things.templates[list.objects[x].template], name)
        };
        let module = ai_module(list, object).expect("an AI module");
        // Panicking infantry just bounce off others.
        let panicking = matches!(
            ai(list, object).and_then(|me| me.machine.as_ref()).map(|m| &m.state),
            Some(AiStateId::Wander(w)) if w.panic
        );
        if kind(list, object, "INFANTRY") && panicking {
            return Ok(true);
        }
        ai_mut(list, object, module).is_blocked = true;
        let waiting = ai(list, other).is_some_and(|them| them.waiting_for_path);
        if other_moving && waiting {
            return Ok(false);
        }
        let max_speed = calculate_max_blocked_speed(list, ctx, object, other);
        let state = ai_mut(list, object, module);
        if max_speed < state.cur_max_blocked_speed {
            state.cur_max_blocked_speed = max_speed;
        }
        let other_module = ai_module(list, other).expect("an AI module");
        let id = list.objects[object].id;
        let moving_away =
            crate::ai::moving::is_moving_away_from(crate::ai::ai(list, other, other_module), id);
        if !moving_away && kind(list, other, "INFANTRY") && !kind(list, object, "INFANTRY") {
            // Patch 1.01: a busy unit is not told to move out of the way.
            if list.objects[other].status & OBJECT_STATUS_IS_USING_ABILITY != 0
                || ai(list, other).is_some_and(|them| them.is_busy())
            {
                return Ok(false);
            }
            crate::ai::moving::ai_move_away_from_unit(list, ctx, other, other_module, object)?;
            return Ok(false);
        }
        let state = ai_mut(list, object, module);
        if state.blocked_frames == 0 {
            state.blocked_frames = 1;
        }
        if need_to_rotate(list, ctx, object, module)? {
            // Turning, its blocked frames do not accumulate.
            ai_mut(list, object, module).blocked_frames = 1;
            return Ok(false);
        }
        // Facing the right way, it may be stuck.
        if !other_moving {
            ai_mut(list, object, module).is_blocked_and_stuck = true;
            return Ok(false);
        }
        let other_module = ai_module(list, other).expect("an AI module");
        if blocked_by(list, ctx, other, object)?
            && !need_to_rotate(list, ctx, other, other_module)?
            && !has_higher_path_priority(list, ctx, object, other)
        {
            crate::ai::moving::ai_move_away_from_unit(list, ctx, object, module, other)?;
        }
        // Otherwise it waits.
        return Ok(false);
    }
    // Dead infantry get pushed around by crushers.
    if ai(list, object).is_some_and(|me| me.is_ai_dead)
        && kind_of!(
            &ctx.things.templates[list.objects[object].template],
            "INFANTRY"
        )
        && crate::pathfind::destination::can_squish(list, ctx, other, object)
    {
        return Ok(true);
    }
    let (a, b) = (list.objects[object].position, list.objects[other].position);
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    if other_moving || dx * dx + dy * dy >= PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F * 0.25 {
        return Ok(false);
    }
    // A busy unit, or one using an ability, leaves both where they are.
    if ai(list, object).is_some_and(|me| me.is_busy()) {
        return Ok(false);
    }
    if list.objects[object].status & OBJECT_STATUS_IS_USING_ABILITY != 0 {
        return Ok(false);
    }
    // `isIdle` is asked as of now: a landed Chinook whose last rider got in
    // during this frame is idle again (`ChinookAIUpdate::isIdle`).
    for (unit, mut safe) in [(object, a), (other, b)] {
        let module = ai_module(list, unit).expect("an AI module");
        if !crate::ai::is_idle_now(list, unit, module) {
            continue;
        }
        adjust_to_possible_destination(list, ctx, unit, &mut safe)?;
        ai_move_to_position(list, ctx, unit, module, safe, CommandSource::Ai)?;
    }
    Ok(false)
}

/// `PhysicsBehavior::onCollide` with another object: none between a
/// container and what it holds, two parachuting objects, or an object
/// either ignores; none with an object without physics unless it is
/// immobile; and an AI object leaves it to its AI unless dead or
/// parachuting into something immobile. Projectiles handle their own
/// through their `ProjectileUpdateInterface`. An object overlapping the
/// other as a crusher or crushee ([`check_for_overlap_collision`]) goes no
/// further. Then the force: between the geometries' centers (in 3D above
/// the terrain, with bounding spheres, else in 2D with bounding circles),
/// overlapping objects push apart by the overlap (at most 5), or, against
/// something immobile, bounce off it as off the ground: the object stops,
/// a parachute is jammed out of it, and a vehicle falling onto a structure
/// crashes (firing its crash weapon and being destroyed). The force is an
/// acceleration over the mass, waking physics.
pub(crate) fn on_collide(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    other: usize,
) -> io::Result<()> {
    if let Some(pui) = crate::projectile::pui(list, ctx, object) {
        return crate::projectile::handle_collision(list, ctx, object, pui, Some(other));
    }
    let o = &list.objects[object];
    let them = &list.objects[other];
    if them.contained_by == Some(object) || o.contained_by == Some(other) {
        return Ok(());
    }
    if o.status & them.status & OBJECT_STATUS_PARACHUTING != 0 {
        return Ok(());
    }
    // The obstacles the AI modules ignore, each way.
    if ai(list, object).is_some_and(|ai| ai.ignore_obstacle == them.id) {
        // A very special case: an infantry colliding with an unmanned
        // vehicle it ignores becomes its new pilot. It is done in the
        // collision so that it applies to every infantry
        // (`PhysicsBehavior::onCollide`).
        let infantry = kind_of!(&ctx.things.templates[o.template], "INFANTRY");
        let unmanned = them.disabled_mask & DISABLED_UNMANNED != 0;
        if infantry && unmanned {
            // other->clearDisabled( DISABLED_UNMANNED );
            crate::properties::clear_disabled(list, other, DISABLED_UNMANNED_INDEX, ctx);
            // other->setCaptured( true );
            list.objects[other].captured = true;
            // other->defect( obj->getTeam(), 0 );
            let team = list.objects[object].team;
            crate::capture::defect(list, ctx, other, team)?;
            // TheScriptEngine->transferObjectName( obj->getName(), other );
            let name = list.objects[object].name.clone();
            crate::script_engine::transfer_object_name(list, &name, other);
            // TheGameLogic->destroyObject( obj );
            crate::destroy::destroy_object(list, ctx, object)?;
        }
        return Ok(());
    }
    if ai(list, other).is_some_and(|ai| ai.ignore_obstacle == o.id) {
        return Ok(());
    }
    let ModuleState::Physics(me) = &o.modules[module].state else {
        unreachable!("a physics module");
    };
    if me.is_ignoring_collisions_with(them.id) {
        return Ok(());
    }
    let other_immobile = kind_of!(&ctx.things.templates[them.template], "IMMOBILE");
    match physics(list, ctx, other) {
        Some(p) if p.is_ignoring_collisions_with(o.id) => return Ok(()),
        None if !other_immobile => return Ok(()),
        _ => {}
    }
    if check_for_overlap_collision(list, ctx, object, module, other)? {
        return Ok(());
    }
    let o = &list.objects[object];
    if ai(list, object).is_some() {
        let falling = o.effectively_dead || o.status & OBJECT_STATUS_PARACHUTING != 0;
        if !(falling && other_immobile) && !process_collision(list, ctx, object, other)? {
            return Ok(());
        }
    }
    collide_force(list, ctx, object, module, other, other_immobile)
}

/// `perpsLogicallyEqual`: equal within 0.15.
fn perps_logically_equal(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.15
}

/// `Coord3D::length` of a 2D vector.
fn length_2d(v: [f32; 2]) -> f32 {
    f64::from(v[0] * v[0] + v[1] * v[1]).sqrt() as f32
}

/// Which of a crushee's points a crusher goes for (`CrushEnum`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum CrushTarget {
    Total,
    FrontEnd,
    BackEnd,
}

/// `PhysicsBehavior::checkForOverlapCollision`: whether the object
/// overlaps the other rather than bouncing off it. Nothing at rest does.
/// One being crushed by the other overlaps passively; one crushing the
/// other (an impossible both-ways crush does neither) overlaps it, at
/// first touch hitting it for no crush damage. Then, unless both its ends
/// are crushed, the crusher picks the end not crushed or else the crushee's
/// point (front, center or back, half its major radius along its facing)
/// closest to its own facing's ray, the ties by the closer point; past that
/// point (behind the crusher) and within 1.5 times that offset, the crushee
/// is crushed to death.
fn check_for_overlap_collision(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    other: usize,
) -> io::Result<bool> {
    let ModuleState::Physics(me) = &list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    if me.vel.iter().all(|v| v.abs() < 0.01) {
        return Ok(false);
    }
    let crushing = can_crush(list, ctx, object, other);
    let being_crushed = can_crush(list, ctx, other, object);
    if crushing && being_crushed {
        return Ok(false);
    }
    if being_crushed {
        return Ok(true);
    }
    if !crushing {
        return Ok(false);
    }
    let other_id = list.objects[other].id;
    let ModuleState::Physics(me) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    if me.current_overlap != other_id {
        me.current_overlap = other_id;
    }
    if me.previous_overlap != other_id {
        attempt_no_crush_damage(list, ctx, other, object)?;
    }

    let (front_crushed, back_crushed) = crate::body::crushed(&list.objects[other]);
    if front_crushed && back_crushed {
        return Ok(true);
    }
    let (crusher_pos, crushee_pos) = (list.objects[object].position, list.objects[other].position);
    let dir = unit_direction_2d(&list.objects[object]);
    let crushee_dir = unit_direction_2d(&list.objects[other]);
    let offset_distance = list.objects[other].geometry.major_radius / 2.0;
    let offset = [
        crushee_dir[0] * offset_distance,
        crushee_dir[1] * offset_distance,
    ];
    let to_point = |sign: f32| {
        [
            crushee_pos[0] + sign * offset[0] - crusher_pos[0],
            crushee_pos[1] + sign * offset[1] - crusher_pos[1],
        ]
    };
    let perp = |v: [f32; 2]| {
        let ray = v[0] * dir[0] + v[1] * dir[1];
        length_2d([ray * dir[0] - v[0], ray * dir[1] - v[1]])
    };
    let (front, back, center) = (to_point(1.0), to_point(-1.0), to_point(0.0));
    let (front_perp, back_perp, center_perp) = (perp(front), perp(back), perp(center));
    let closer = |a: [f32; 2], b: [f32; 2], ta: CrushTarget, tb: CrushTarget| {
        if length_2d(a) < length_2d(b) {
            ta
        } else {
            tb
        }
    };
    use CrushTarget::{BackEnd, FrontEnd, Total};
    let target = if front_crushed {
        BackEnd
    } else if back_crushed {
        FrontEnd
    } else if front_perp <= center_perp && front_perp <= back_perp {
        if perps_logically_equal(front_perp, center_perp) {
            closer(front, center, FrontEnd, Total)
        } else if perps_logically_equal(front_perp, back_perp) {
            closer(front, back, FrontEnd, BackEnd)
        } else {
            FrontEnd
        }
    } else if back_perp <= center_perp && back_perp <= front_perp {
        if perps_logically_equal(back_perp, center_perp) {
            closer(back, center, BackEnd, Total)
        } else if perps_logically_equal(back_perp, front_perp) {
            closer(back, front, BackEnd, FrontEnd)
        } else {
            BackEnd
        }
    } else if perps_logically_equal(center_perp, front_perp) {
        closer(center, front, Total, FrontEnd)
    } else if perps_logically_equal(center_perp, back_perp) {
        closer(center, back, Total, BackEnd)
    } else {
        Total
    };
    let too_far_sqr = 2.25 * offset_distance * offset_distance;
    let [dx, dy] = match target {
        Total => center,
        FrontEnd => front,
        BackEnd => back,
    };
    let dot = dir[0] * dx + dir[1] * dy;
    if dot < 0.0 && dx * dx + dy * dy < too_far_sqr {
        let name = |names: &[&str], wanted: &str| {
            names
                .iter()
                .position(|&n| n == wanted)
                .expect("a known name")
        };
        let info = crate::body::DamageInfo {
            damage_type: name(&iron_dunes_data::armor::DAMAGE_TYPE_NAMES, "CRUSH"),
            death_type: name(&iron_dunes_data::armor::DEATH_NAMES, "CRUSHED"),
            kill: false,
            source: Some(object),
            amount: 999_999.0,
            status_type: 0,
        };
        crate::body::attempt_damage(list, ctx, other, &info)?;
    }
    Ok(true)
}

/// `attemptDamage` of crush damage with no amount
/// (`ea-PhysicsUpdate.cpp:1490-1499`), which only triggers the minor damage
/// effects. It is the whole `attemptDamage`: an inactive body, an
/// indestructible or effectively dead one take none, and armor leaves the
/// rest nothing, so no health changes. The tail still runs
/// (`ea-ActiveBody.cpp:680-726`): a repulsable object (when repulsors are
/// on) becomes a repulsor, and a human player with retaliation mode on
/// sends its idle units near the crushee after the crusher. A hive
/// structure passes it on, or swallows it, as any other damage.
fn attempt_no_crush_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    source: usize,
) -> io::Result<()> {
    let name = |names: &[&str], wanted: &str| {
        names
            .iter()
            .position(|&n| n == wanted)
            .expect("a known name")
    };
    let info = crate::body::DamageInfo {
        damage_type: name(&iron_dunes_data::armor::DAMAGE_TYPE_NAMES, "CRUSH"),
        death_type: name(&iron_dunes_data::armor::DEATH_NAMES, "CRUSHED"),
        kill: false,
        source: Some(source),
        amount: 0.0,
        status_type: 0,
    };
    crate::body::attempt_damage(list, ctx, object, &info)
}

/// `SpecialAbilityUpdate::createSpecialObject`'s physics setup: the pitch
/// rate becomes the center of mass offset, and airborne friction is off.
pub(crate) fn prepare_special_object(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) {
    let Some(module) = physics_module(list, ctx, object) else {
        return;
    };
    let Some(ModuleData::PhysicsBehavior(data)) = module_data(list, ctx, object, module) else {
        unreachable!("a physics module");
    };
    let pitch_rate = data.center_of_mass_offset;
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    p.pitch_rate = pitch_rate;
    set_has_pitch_roll_yaw(p);
    p.flags &= !APPLY_FRICTION2D_WHEN_AIRBORNE;
}

/// `setPitchRate`, `setYawRate` and `setRollRate`, in that order.
pub(crate) fn set_pitch_yaw_roll_rates(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    [pitch, yaw, roll]: [f32; 3],
) {
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    p.pitch_rate = pitch;
    p.yaw_rate = yaw;
    p.roll_rate = roll;
    set_has_pitch_roll_yaw(p);
}

/// What each of `setPitchRate`, `setYawRate` and `setRollRate` ends with.
pub(crate) fn set_has_pitch_roll_yaw(p: &mut Physics) {
    if p.pitch_rate != 0.0 || p.yaw_rate != 0.0 || p.roll_rate != 0.0 {
        p.flags |= HAS_PITCHROLLYAW;
    } else {
        p.flags &= !HAS_PITCHROLLYAW;
    }
}

/// `transferVelocityTo` and `setIgnoreCollisionsWith`, from a launcher to
/// its projectile.
pub(crate) fn launch_from(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    projectile: usize,
    launcher: usize,
) {
    let (Some(from), Some(to)) = (
        physics_module(list, ctx, launcher),
        physics_module(list, ctx, projectile),
    ) else {
        return;
    };
    let ModuleState::Physics(p) = &list.objects[launcher].modules[from].state else {
        unreachable!("a physics module");
    };
    let vel = p.vel;
    let id = list.objects[launcher].id;
    let ModuleState::Physics(p) = &mut list.objects[projectile].modules[to].state else {
        unreachable!("a physics module");
    };
    for (v, add) in p.vel.iter_mut().zip(vel) {
        *v += add;
    }
    p.vel_mag = INVALID_VEL_MAG;
    p.ignore_collisions_with = id;
}

/// `GeometryInfo::getCenterPosition`: a sphere's center is its position,
/// others' are half their height above.
pub(crate) fn center_position(o: &Object) -> [f32; 3] {
    let mut center = o.position;
    if GEOMETRY_NAMES[o.geometry.geometry_type] != "SPHERE" {
        center[2] += o.geometry.height * 0.5;
    }
    center
}

/// `Matrix3D::Get_X_Vector` of the object's transform.
pub(crate) fn x_vector(o: &Object) -> [f32; 3] {
    match &o.rotation {
        Some(r) => [r[0][0], r[1][0], r[2][0]],
        None => {
            let dir = unit_direction_2d(o);
            [dir[0], dir[1], 0.0]
        }
    }
}

/// `FROM_BOUNDINGSPHERE_3D` squared, by `distCalcProc_BoundaryAndBoundary_3D`:
/// none when the spheres touch.
pub(crate) fn bounding_sphere_distance_sqr(a: &Object, b: &Object) -> f32 {
    let (ca, cb) = (center_position(a), center_position(b));
    let d = [0, 1, 2].map(|i| cb[i] - ca[i]);
    let actual_sqr = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    let total = bounding_sphere_radius(&a.geometry) + bounding_sphere_radius(&b.geometry);
    if total <= 0.0 {
        return actual_sqr;
    }
    let shrunken = actual_sqr.sqrt() - total;
    if shrunken <= 0.0 {
        0.0
    } else {
        shrunken * shrunken
    }
}

/// `getBoundingSphereRadius`, which `calcBoundingStuff` keeps.
pub(crate) fn bounding_sphere_radius(geometry: &GeometryInfo) -> f32 {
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

/// `sqr(delta.z) + sqr(delta.y) + sqr(delta.x)` as the retail build
/// evaluates the 3D distance squared. The vc6 code loads `z`, then `y`,
/// squares and adds them, then squares and adds `x` (`0x5a6e6c`-`0x5a6e8c`);
/// the last addition's grouping decides the low bit. In `12-11-35` the
/// debris 237/234 pair at frame 3186 has `dist` `3F9B18A4` in retail and
/// `3F9B18A5` with the written `x*x + y*y + z*z` order.
fn collision_distance_sqr_3d(delta: [f32; 3]) -> f32 {
    delta[2] * delta[2] + delta[1] * delta[1] + delta[0] * delta[0]
}

/// The rest of `PhysicsBehavior::onCollide`: the force of the collision.
fn collide_force(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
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
    let above_terrain = o.position[2]
        - crate::ai::clipped_layer_height(
            &list.bridges,
            &list.pathfinder,
            ctx,
            o.position[0],
            o.position[1],
            o.layer,
        )?
        > 0.0;
    let (us_radius, them_radius, dist_sqr) = if above_terrain {
        (
            bounding_sphere_radius(&o.geometry),
            bounding_sphere_radius(&them.geometry),
            collision_distance_sqr_3d(delta),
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
        kind_of!(&ctx.things.templates[o.template], "VEHICLE"),
    );
    // `getMass`, which adds the contained items for the bounce factor.
    let us_mass = get_mass(list, ctx, object);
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
            // Don't let it intersect buildings. Applying a force won't work,
            // as it is usually braking. Jam it, as its outermost container.
            let mut bounce = object;
            while let Some(container) = list.objects[bounce].contained_by {
                bounce = container;
            }
            let distance = us_radius * 0.1;
            let mut at = list.objects[bounce].position;
            at[0] -= distance * delta[0] / dist;
            at[1] -= distance * delta[1] / dist;
            crate::object::set_position(list, ctx, bounce, at)?;
            if let Some(physics) = physics_module(list, ctx, bounce) {
                if let ModuleState::Physics(p) = &mut list.objects[bounce].modules[physics].state {
                    crate::ai::locomotion::scrub_velocity_2d(p, 0.0);
                }
            }
            return Ok(());
        }
        let stiffness = ctx.minefield.structure_stiffness.clamp(0.01, 0.99);
        if p.vel_mag == INVALID_VEL_MAG {
            let [x, y, z] = p.vel;
            p.vel_mag = crate::physics::vel_magnitude_of([x, y, z]);
        }
        // MINBOUNCESPEED, in single precision.
        let min_bounce_speed = 1.0f32 / (30.0f32 * 5.0f32);
        let mag = p.vel_mag.max(min_bounce_speed);
        let factor = -mag * us_mass * stiffness;
        if delta[2] < 0.0 && z >= ctx.body.default_structure_rubble_height {
            let structure = kind_of!(
                &ctx.things.templates[list.objects[other].template],
                "STRUCTURE"
            );
            // A vehicle falling on something crashes; into a building, it
            // blows up, and whatever falls on one is destroyed (it does not die).
            let Some(ModuleData::PhysicsBehavior(data)) = module_data(list, ctx, object, module)
            else {
                unreachable!("a physics module");
            };
            let weapon = if structure {
                data.vehicle_crashes_into_building_weapon
            } else {
                data.vehicle_crashes_into_non_building_weapon
            };
            if vehicle {
                if let Some(template) = weapon.and_then(|key| ctx.weapons.get(key)) {
                    let pos = list.objects[object].position;
                    crate::weapon::fire_temp_weapon_at_position(list, ctx, object, template, pos)?;
                }
            }
            if structure {
                return crate::destroy::destroy_object(list, ctx, object);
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

/// `getVelocityMagnitude`.
/// The magnitude `getVelocityMagnitude` caches. Its compiled body, out of
/// line (0x5a66c0) and inlined in `onCollide` (0x5a7026), sums
/// `(z² + y²) + x²`, not the source's `x² + y² + z²`.
pub(crate) fn vel_magnitude_of(vel: [f32; 3]) -> f32 {
    let [x, y, z] = vel;
    (z * z + y * y + x * x).sqrt()
}

pub(crate) fn velocity_magnitude(list: &mut ObjectList, object: usize, module: usize) -> f32 {
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    if p.vel_mag == INVALID_VEL_MAG {
        p.vel_mag = vel_magnitude_of(p.vel);
    }
    p.vel_mag
}

/// `transferVelocityTo`: the other takes on this one's velocity too.
pub(crate) fn transfer_velocity_to(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    from: usize,
    to: usize,
) {
    let (Some(a), Some(b)) = (
        physics_module(list, ctx, from),
        physics_module(list, ctx, to),
    ) else {
        return;
    };
    let ModuleState::Physics(p) = &list.objects[from].modules[a].state else {
        unreachable!("a physics module");
    };
    let vel = p.vel;
    let ModuleState::Physics(p) = &mut list.objects[to].modules[b].state else {
        unreachable!("a physics module");
    };
    for (v, add) in p.vel.iter_mut().zip(vel) {
        *v += add;
    }
    p.vel_mag = INVALID_VEL_MAG;
}

/// `applyMotiveForce` of the object's physics, if it has any.
pub(crate) fn apply_motive_force_of(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    force: [f32; 3],
) {
    if let Some(module) = physics_module(list, ctx, object) {
        crate::ai::apply_motive_force(list, ctx, object, module, force);
    }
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
    let mass_inv = 1.0 / get_mass(list, ctx, object);
    let dir = unit_direction_2d(&list.objects[object]);
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module");
    };
    let mut force = force;
    // A motive object only accepts the lateral acceleration.
    if p.motive_force_expires > now {
        let lateral = force[0] * -dir[1] + force[1] * dir[0];
        force[0] = lateral * -dir[1];
        force[1] = lateral * dir[0];
    }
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

/// `getForwardFriction` and `getLateralFriction`'s limits.
fn friction(f: f32) -> f32 {
    f.clamp(0.01, 0.99)
}

/// `getMass`: its own and that of everything it contains.
///
/// `OpenContain::getContainedItemsMass` sums the physics mass of every
/// contained item, and no contain kind overrides it
/// (`reference/ea-OpenContain.cpp:767-778`). Some contain states keep no
/// list of their own in this port (an open contain, a cave), so the
/// container link every add-to-contain maintains is the common source. A
/// stock object has one contain module (`reference/ea-Object.cpp:428-432`),
/// so that link is the same set its list would walk, in creation order; a
/// contained object without physics adds nothing, as the original's null
/// check does.
pub(crate) fn get_mass(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> f32 {
    let o = &list.objects[object];
    let Some(module) = physics_module(list, ctx, object) else {
        return 0.0;
    };
    let ModuleState::Physics(p) = &o.modules[module].state else {
        unreachable!("a physics module");
    };
    let mut mass = p.mass;
    // The whole list in index order, skipping objects never held here.
    for &rider in list.rider_candidates.candidates(object) {
        if list.objects[rider].contained_by == Some(object) {
            mass += get_mass(list, ctx, rider);
        }
    }
    mass
}

/// `INVALID_VEL_MAG`.
pub(crate) const INVALID_VEL_MAG: f32 = -1.0;
/// `DEFAULT_LATERAL_FRICTION`.
const DEFAULT_LATERAL_FRICTION: f32 = 0.15;
/// `OBJECT_STATUS_BRAKING`.
const OBJECT_STATUS_BRAKING: u128 = 1 << 15;
/// `OBJECT_STATUS_DECK_HEIGHT_OFFSET`.
const OBJECT_STATUS_DECK_HEIGHT_OFFSET: u128 = 1 << 29;
/// `DISABLED_FREEFALL`.
const DISABLED_FREEFALL: u32 = 1 << DISABLED_FREEFALL_INDEX;
const DISABLED_FREEFALL_INDEX: usize = 7;

/// The rotations of `Matrix3D::Rotate_X`, `_Y` and `_Z`
/// (`reference/ea-matrix3d.h`), as the vc6 build evaluates them.
///
/// `FSIN`/`FCOS` keep a 64-bit significand; the FPU precision control
/// rounds only the arithmetic to `Real` (24 bits), so each product and
/// sum is rounded to `f32` while the sine and cosine are not. The
/// original compiled the trig inline and kept it on the x87 stack; see
/// `crates/engine-core/src/fast_math.rs` for the instruction model.
fn x87_mul_to_f32(value: X87Dd, factor: f32) -> f32 {
    let product = value.mul(X87Dd::from_f64(f64::from(factor)));
    x87_round_to_f32(product.hi, product.lo)
}

/// `hi + lo` rounded to the 24-bit significand the precision control
/// gives an x87 register, whose exponent range is the extended one: a
/// result below `f32::MIN_POSITIVE` keeps all 24 bits until it is stored.
pub(crate) fn x87_round_to_reg24(hi: f64, lo: f64) -> f64 {
    if !hi.is_finite() || hi == 0.0 {
        return hi;
    }
    // Scale by a power of two into the normal `f32` range (exact), round
    // there, and scale back (exact again: the result has 24 bits).
    let exponent = ((hi.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    let scale = f64::from_bits(((1023 - exponent) as u64) << 52);
    let rounded = x87_round_to_f32(hi * scale, lo * scale);
    f64::from(rounded) / scale
}

/// `c * a + s * b` (or `c * a - s * b`) as the x87 evaluates a rotated
/// matrix element: each product and the sum are rounded to 24 bits in a
/// register and only the store (`FSTP` to a `Real`) rounds to `f32`,
/// which matters only when a product falls below `f32::MIN_POSITIVE`.
/// `a` is multiplied by the angle's extended cosine (its sine when
/// `c_is_sin`) and `b` by the other, each by [`rotate_product`].
fn x87_rotate_element(trig: &X87SinCosExt, c_is_sin: bool, a: f32, b: f32, minus: bool) -> f32 {
    let first = rotate_product(trig, c_is_sin, a);
    let second = rotate_product(trig, !c_is_sin, b);
    let second = if minus { -second } else { second };
    let sum = X87Dd::from_f64(first).add(X87Dd::from_f64(second));
    x87_round_to_reg24(sum.hi, sum.lo) as f32
}

/// The extended sine (or cosine) times `value`, rounded to 24 bits in a
/// register. Where the rounding is decided without the series and the
/// product is well inside the normal `f32` range, the register's 24-bit
/// rounding is the `f32` one; otherwise the series' product is rounded.
fn rotate_product(trig: &X87SinCosExt, sin: bool, value: f32) -> f64 {
    let decided = if sin {
        trig.decided_mul_sin(value)
    } else {
        trig.decided_mul_cos(value)
    };
    if let Some(product) = decided.filter(|p| p.abs() >= 2.0 * f32::MIN_POSITIVE) {
        return f64::from(product);
    }
    let (s, c) = trig.extended();
    let product = (if sin { s } else { c }).mul(X87Dd::from_f64(f64::from(value)));
    x87_round_to_reg24(product.hi, product.lo)
}

fn rotate_sin_cos(theta: f32) -> (X87Dd, X87Dd) {
    let (sin, cos) = x87_sin_cos_dd(theta);
    (sin.round_to_x87(), cos.round_to_x87())
}

fn rotate_x(m: &mut [[f32; 3]; 3], theta: f32) {
    let trig = X87SinCosExt::new(theta);
    for row in m {
        let (t1, t2) = (row[1], row[2]);
        row[1] = x87_rotate_element(&trig, false, t1, t2, false);
        row[2] = x87_rotate_element(&trig, false, t2, t1, true);
    }
}

fn rotate_y(m: &mut [[f32; 3]; 3], theta: f32) {
    let trig = X87SinCosExt::new(theta);
    for row in m {
        let (t1, t2) = (row[0], row[2]);
        row[0] = x87_rotate_element(&trig, false, t1, t2, true);
        row[2] = x87_rotate_element(&trig, true, t1, t2, false);
    }
}

fn rotate_z(m: &mut [[f32; 3]; 3], theta: f32) {
    let trig = X87SinCosExt::new(theta);
    for row in m {
        let (t1, t2) = (row[0], row[1]);
        row[0] = x87_rotate_element(&trig, false, t1, t2, false);
        row[1] = x87_rotate_element(&trig, false, t2, t1, true);
    }
}

/// `calcRandomForce` of `ObjectCreationList.cpp` and
/// `SlowDeathBehavior.cpp`: `Matrix3D(1)` scaled by `mag`, then
/// `Rotate_Z(angle)` and `Rotate_Y(-pitch)`, whose X vector is the force.
/// The out-of-line rotations multiply by the unrounded `FSIN`/`FCOS`.
pub(crate) fn random_force_vector(angle: f32, pitch: f32, mag: f32) -> [f32; 3] {
    let mut m = [[mag, 0.0, 0.0], [0.0, mag, 0.0], [0.0, 0.0, mag]];
    rotate_z(&mut m, angle);
    rotate_y(&mut m, -pitch);
    [m[0][0], m[1][0], m[2][0]]
}

/// [`random_force_vector`] as `ApplyRandomForceNugget::create` compiles
/// it, with `calcRandomForce` and both rotations inlined (the build that
/// tracks the recordings, `generalszh-rng.exe`, `0x609a38`-`0x609ac5`).
/// `Rotate_Z` keeps `FSIN` and `FCOS` on the x87 stack, as the out-of-line
/// one does, but the inlined `Rotate_Y` stores its `FSIN` to the `Real`
/// `s` (`fstp [esp+0x64]`) before `FCOS` runs, so its sine products take
/// the rounded sine and only the cosine stays extended.
pub(crate) fn random_force_vector_inlined(angle: f32, pitch: f32, mag: f32) -> [f32; 3] {
    let mut m = [[mag, 0.0, 0.0], [0.0, mag, 0.0], [0.0, 0.0, mag]];
    rotate_z(&mut m, angle);
    let (s, c) = rotate_sin_cos(-pitch);
    let s = x87_round_to_f32(s.hi, s.lo);
    for row in &mut m {
        let (t1, t2) = (row[0], row[2]);
        row[0] = x87_mul_to_f32(c, t1) - t2 * s;
        row[2] = t1 * s + x87_mul_to_f32(c, t2);
    }
    [m[0][0], m[1][0], m[2][0]]
}

/// `a * b` loaded, multiplied in an x87 register (24-bit significand,
/// extended exponent) and stored to a `Real`. The product of two `f32`s is
/// exact in `f64`, so this differs from an `f32` multiply only when the
/// product is below `f32::MIN_POSITIVE` and the store rounds it again.
fn x87_mul_store(a: f32, b: f32) -> f32 {
    x87_round_to_reg24(f64::from(a) * f64::from(b), 0.0) as f32
}

/// `applyYPRDamping`. Each `*=` is an x87 `FMUL` rounded to the register's
/// 24-bit significand and then an `FSTP` to the `Real` member, so a rate
/// that has decayed below `f32::MIN_POSITIVE` is rounded twice.
fn apply_ypr_damping(p: &mut Physics, factor: f32) {
    p.pitch_rate = x87_mul_store(p.pitch_rate, factor);
    p.roll_rate = x87_mul_store(p.roll_rate, factor);
    p.yaw_rate = x87_mul_store(p.yaw_rate, factor);
    if p.pitch_rate != 0.0 || p.roll_rate != 0.0 || p.yaw_rate != 0.0 {
        p.flags |= HAS_PITCHROLLYAW;
    } else {
        p.flags &= !HAS_PITCHROLLYAW;
    }
}

/// `Object::getCarrierDeckHeight`: the landing deck height offset of the
/// producer's first parking place behavior (a flight deck or a parking
/// place), else 0.
pub(crate) fn carrier_deck_height(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> f32 {
    let Some(producer) = list.find(list.objects[object].producer) else {
        return 0.0;
    };
    for m in 0..list.objects[producer].modules.len() {
        match module_data(list, ctx, producer, m) {
            Some(ModuleData::FlightDeckBehavior(d)) => return d.landing_deck_height_offset,
            Some(ModuleData::ParkingPlaceBehavior(d)) => return d.landing_deck_height_offset,
            _ => {}
        }
    }
    0.0
}

/// `PhysicsBehavior::update`'s position integration. A braking object does
/// not move by its velocity in x and y; a non-projectile braking object is
/// still adjusted in z, while a braking projectile is not moved at all
/// because the locomotor cheats it straight to the goal
/// (`reference/ea-PhysicsUpdate.cpp:673-687`).
fn integrate_position(status: u128, projectile: bool, pos: &mut [f32; 3], vel: [f32; 3]) {
    if status & OBJECT_STATUS_BRAKING == 0 {
        for i in 0..3 {
            pos[i] += vel[i];
        }
    } else if !projectile {
        pos[2] += vel[2];
    }
}

/// `PhysicsBehavior::update` for an object not spinning, pushed or
/// moving across the ground: gravity pulls it, the ground stops it (or
/// keeps it, if it sticks to the ground), and the transform is set again,
/// taking the orientation from the rotation (`Get_Z_Rotation`, a double
/// `atan2` rounded to single precision). A bounce rights it at that yaw
/// after the stunned destruction test.
/// It sleeps forever once at rest on the ground. Stun relief, the
/// shockwave that sets the flag, the stun bounce's destruction test and
/// freefall are ported: a parachute's `IS_IN_FREEFALL` disables the object
/// with `DISABLED_FREEFALL` while it is above the ground, and the update
/// clears both when it lands. An object tilted to the terrain's
/// slope when it was placed or turned moves its already aligned
/// transform like any other, the update not aligning it again. A jet on a
/// carrier's deck (with its deck height status) stands on the deck, the
/// carrier's deck height above the ground, and taxiing there it has
/// friction as on the ground.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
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
    // A braking object's z is held only for KINDOF_PROJECTILE, and `m_pui`
    // (`getPui`, which falling damage spares) also needs that kind: a
    // MissileAIUpdate object without it, such as ShockWave's V1FlyingBomb,
    // is neither (`ea-PhysicsUpdate.cpp:240-252, 676`).
    let projectile_kind = kind_of!(thing, "PROJECTILE");
    let projectile = projectile_kind
        && o.modules.iter().any(|m| match m.kind {
            ModuleKind::Behavior(i) => {
                PROJECTILE_MODULES.contains(&thing.behavior_modules[i].name.as_slice())
            }
            ModuleKind::Helper(_) => false,
        });
    // `isAboveTerrain` and `isSignificantlyAboveTerrain` read the height
    // `Thing` caches: what it was when last asked since the object moved,
    // even if the terrain under it has been flattened since.
    let start_height = crate::ai::height_above_terrain(list, ctx, object)?;
    let airborne_at_start = start_height > 0.0;
    let held = o.disabled_mask & DISABLED_HELD != 0;
    let significantly_above = start_height > -(3.0 * 3.0) * globals.gravity;
    let (status, layer, pos) = (o.status, o.layer, o.position);
    let rotation = o
        .rotation
        .unwrap_or_else(|| crate::art::orientation_rotation(o.orientation));
    // `handleBounce` reads the object's transform matrix, which the update
    // has not written yet: it is the previous frame's rotation.
    let previous_rotation = rotation;
    // applyFrictionalForces: taxiing on a deck with a height offset.
    let on_deck = status & OBJECT_STATUS_DECK_HEIGHT_OFFSET != 0;
    let deck_taxiing = on_deck
        && ai_module(list, object).is_some_and(|m| match &list.objects[object].modules[m].state {
            ModuleState::Ai(ai) => ai.current_locomotor_set == Some(LOCOMOTORSET_TAXIING),
            _ => false,
        });
    let deck_height = if on_deck {
        carrier_deck_height(list, ctx, object)
    } else {
        0.0
    };
    let mass = get_mass(list, ctx, object);
    let dir = unit_direction_2d(&list.objects[object]);
    let mut entered_freefall = false;
    // The stun's model conditions, changed once the module is let go.
    let mut stun_relieved = false;
    let mut stunned_landing = false;
    let mut bounced = false;
    // The matrix `handleBounce` sets internally; the update's final
    // writeback overwrites it with the local spun matrix unless a bounce
    // force was produced.
    let mut bounce_righted: Option<[[f32; 3]; 3]> = None;
    let mut ground_z = 0.0;
    let mut new_pos = pos;
    // `activeVelZ` and handleBounce's force.
    let mut active_vel_z = 0.0;
    let mut bounce_force = 0.0;
    let mut rotation = rotation;
    {
        let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
            unreachable!("a physics module");
        };
        if p.flags & UPDATE_EVER_RUN == 0 {
            set_flag(p, WAS_AIRBORNE_LAST_FRAME, airborne_at_start);
        }
        p.prev_accel = p.accel;
        if !held {
            // The original has no `STICK_TO_TERRAIN_SLOPE` branch here:
            // the transform aligned when the object was placed or turned
            // (`Thing::setPosition`/`setOrientation`) is integrated and
            // written back, keeping its tilt. The update does not align it
            // on the terrain again (reference/ea-PhysicsUpdate.cpp:652,
            // :762-825).
            p.accel[2] += globals.gravity;
            if p.flags & APPLY_FRICTION2D_WHEN_AIRBORNE != 0 || !significantly_above || deck_taxiing
            {
                apply_ypr_damping(p, 1.0 - DEFAULT_LATERAL_FRICTION);
                if p.vel[0] != 0.0 || p.vel[1] != 0.0 {
                    let lateral = p.vel[0] * -dir[1] + p.vel[1] * dir[0];
                    let lateral_vel = [lateral * -dir[1], lateral * dir[0]];
                    let lf = mass * friction(data.lateral_friction + p.extra_friction);
                    let mut accel = [-(lf * lateral_vel[0]), -(lf * lateral_vel[1]), 0.0];
                    let motive = p.motive_force_expires > now;
                    if !motive {
                        let forward = p.vel[0] * dir[0] + p.vel[1] * dir[1];
                        let forward_vel = [forward * dir[0], forward * dir[1]];
                        let ff = mass * friction(data.forward_friction + p.extra_friction);
                        accel[0] += -(ff * forward_vel[0]);
                        accel[1] += -(ff * forward_vel[1]);
                    } else {
                        // applyForce: only the lateral part.
                        let lateral = accel[0] * -dir[1] + accel[1] * dir[0];
                        accel[0] = lateral * -dir[1];
                        accel[1] = lateral * dir[0];
                    }
                    let mass_inv = 1.0 / mass;
                    for (a, f) in p.accel.iter_mut().zip(accel) {
                        *a += f * mass_inv;
                    }
                }
            } else {
                // `getAerodynamicFriction` adds the extra friction and clamps
                // to [MIN_AERO_FRICTION, MAX_FRICTION] = [0, 0.99]
                // (`reference/ea-PhysicsUpdate.cpp:283-289`).
                let aerodynamics = -(data.aerodynamic_friction + p.extra_friction).clamp(0.0, 0.99);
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
            integrate_position(status, projectile_kind, &mut new_pos, p.vel);
            // Check when to clear the stunned status.
            if p.flags & IS_STUNNED != 0
                && (p.vel.iter().all(|v| v.abs() < STUN_RELIEF_EPSILON) || !significantly_above)
            {
                p.flags &= !IS_STUNNED;
                // `clearModelConditionState(MODELCONDITION_STUNNED)`
                // (`ea-PhysicsUpdate.cpp:704-705`).
                stun_relieved = true;
            }
            if p.flags & HAS_PITCHROLLYAW != 0 {
                let factor = data.pitch_roll_yaw_factor;
                let mut pitch = p.pitch_rate * factor;
                // A center of mass listing dampens the pitch towards straight
                // down or straight up.
                let offset = data.center_of_mass_offset;
                if offset != 0.0 {
                    // Retail (0x5a5149-0x5a51af in the rng build) leaves
                    // `FPATAN`'s result on the x87 stack: the difference
                    // from pi/2 is the first thing rounded to `Real`, and
                    // the sine of that multiplies the rate before it is
                    // rounded too.
                    use iron_dunes_core::fast_math::{
                        x87_atan2_dd, x87_mul_ext, x87_round_to_f32, x87_sin_cos_ext, X87Dd,
                    };
                    let x = [rotation[0][0], rotation[1][0], rotation[2][0]];
                    let xy = (x[0] * x[0] + x[1] * x[1]).sqrt();
                    let pitch_angle = x87_atan2_dd(x[2], xy).round_to_x87();
                    let half_pi = X87Dd::from_f64(f64::from(std::f32::consts::FRAC_PI_2));
                    let remaining = if offset > 0.0 {
                        half_pi.sub(pitch_angle)
                    } else {
                        pitch_angle.sub(half_pi)
                    };
                    let remaining = x87_round_to_f32(remaining.hi, remaining.lo);
                    pitch = x87_mul_ext(pitch, x87_sin_cos_ext(remaining).0);
                }
                rotate_x(&mut rotation, p.roll_rate * factor);
                rotate_y(&mut rotation, pitch);
                rotate_z(&mut rotation, p.yaw_rate * factor);
            }
            let layer_z = crate::ai::clipped_layer_height(
                &list.bridges,
                &list.pathfinder,
                ctx,
                new_pos[0],
                new_pos[1],
                layer,
            )?;
            ground_z = layer_z + deck_height;
            // handleBounce: if it is falling, it is set to its yaw, level or
            // upside down (a z axis not above zero). This frame's spin above
            // is already in `rotation`; the transform below writes it back.
            if p.flags & ALLOW_BOUNCE != 0 && new_pos[2] <= ground_z {
                let stiffness = globals.ground_stiffness.clamp(0.01, 0.99);
                let vz = p.vel[2];
                let desired_accel_z = if old_z > ground_z && vz < 0.0 {
                    vz.abs() * stiffness
                } else {
                    0.0
                };
                apply_ypr_damping(p, 0.7);
                bounce_force = mass * desired_accel_z;
                if vz < 0.0 {
                    let yaw = iron_dunes_core::fast_math::x87_atan2(
                        previous_rotation[1][0],
                        previous_rotation[0][0],
                    );
                    let roll = if previous_rotation[2][2] > 0.0 {
                        0.0
                    } else {
                        std::f32::consts::PI
                    };
                    bounce_righted = Some(set_angles_yaw_roll(yaw, roll));
                }
                if bounce_force <= 0.0 {
                    // `handleBounce` restores `m_originalAllowBounce`,
                    // which the original never assigns; the pool leaves it
                    // false. So the first zero-force bounce clears the
                    // flag, and later frames do not damp or right again.
                    set_flag(p, ALLOW_BOUNCE, false);
                }
            }
            bounced = bounce_force > 0.0;
            active_vel_z = p.vel[2];
        }
    }
    // handleBounce calls testStunnedUnitForDestruction when it returns a
    // bounce force, before the ground-slam adjustment. A stunned object
    // that is upside down, off the map, or on a cliff or in water it has
    // no locomotor for is killed.
    let bounce_matrix = bounce_righted.unwrap_or(previous_rotation);
    if let Some(r) = bounce_righted {
        // `handleBounce`'s `setAngles` sets the object's own matrix, at the
        // position it had (`getPosition`), before the destruction test. So a
        // stunned object killed there dies upside down where it was, and its
        // die modules (a `CreateObjectDie`'s LIKE_EXISTING object) copy
        // that matrix. The update's final write below replaces it either way.
        list.objects[object].rotation = Some(r);
        let angle = iron_dunes_core::fast_math::x87_atan2(r[1][0], r[0][0]);
        set_transform(list, ctx, object, pos, angle)?;
    }
    if bounced
        && physics(list, ctx, object).is_some_and(|p| p.flags & IS_STUNNED != 0)
        && stunned_unit_illegal(list, ctx, object, &bounce_matrix)?
    {
        crate::death::kill(list, ctx, object)?;
    }
    let airborne_at_end;
    let end_height;
    let landed;
    let mut falling_damage = None;
    let splat;
    {
        let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
            unreachable!("a physics module");
        };
        if !held {
            if new_pos[2] <= ground_z {
                let dz = ground_z - new_pos[2];
                p.vel[2] += dz;
                if p.vel[2] > 0.0 {
                    p.vel[2] = 0.0;
                }
                p.vel_mag = INVALID_VEL_MAG;
                new_pos[2] = ground_z;
                p.flags &= !ALLOW_TO_FALL;
                // A stunned object hitting the ground goes from flailing to
                // just stunned (`ea-PhysicsUpdate.cpp:789-794`).
                stunned_landing = p.flags & IS_STUNNED != 0;
            } else if p.flags & IS_IN_FREEFALL != 0 {
                entered_freefall = true;
            } else if p.flags & STICK_TO_GROUND != 0 && p.flags & ALLOW_TO_FALL == 0 {
                new_pos[2] = ground_z;
            }
        }
        p.accel = [0.0; 3];
        p.previous_overlap = p.current_overlap;
        p.current_overlap = INVALID_ID;
        if bounce_force > 0.0 && p.flags & ALLOW_BOUNCE != 0 {
            p.accel[2] += bounce_force * (1.0 / mass);
        }
        // A held object was not moved: its cached height stands. Otherwise
        // `setTransformMatrix` dropped it and this asks anew.
        end_height = if held {
            start_height
        } else {
            new_pos[2]
                - crate::ai::clipped_layer_height(
                    &list.bridges,
                    &list.pathfinder,
                    ctx,
                    new_pos[0],
                    new_pos[1],
                    layer,
                )?
        };
        airborne_at_end = end_height > 0.0;
        // Compared with last frame, since something holding the object may have
        // moved it. The speed tells how far it fell (v = sqrt(2*g*h)); a steep
        // fall hurts unless it is a projectile, and going down hills does not.
        landed = p.flags & WAS_AIRBORNE_LAST_FRAME != 0
            && !airborne_at_end
            && p.flags & IMMUNE_TO_FALLING_DAMAGE == 0;
        if landed {
            let net_speed = -active_vel_z - data.min_fall_speed_for_damage(globals.gravity);
            const MIN_ANGLE_TAN: f32 = 3.0;
            const TINY_DELTA: f32 = 0.01;
            let steep = |v: f32| v.abs() <= TINY_DELTA || (active_vel_z / v).abs() >= MIN_ANGLE_TAN;
            if net_speed > 0.0 && !projectile && steep(p.vel[0]) && steep(p.vel[1]) {
                falling_damage = Some(net_speed * mass * data.fall_height_damage_factor);
            }
        }
        if !airborne_at_end {
            p.flags &= !IS_IN_FREEFALL;
        }
        let small = p.vel.iter().all(|v| v.abs() < 0.01);
        splat = data.kill_when_resting_on_ground && !airborne_at_end && small;
        p.flags |= UPDATE_EVER_RUN;
        set_flag(p, WAS_AIRBORNE_LAST_FRAME, airborne_at_end);
    }
    let o = &mut list.objects[object];
    if stun_relieved {
        o.module_conditions &= !crate::art::condition_bit("STUNNED");
    }
    if stunned_landing {
        o.module_conditions = (o.module_conditions
            & !crate::art::condition_bit("STUNNED_FLAILING"))
            | crate::art::condition_bit("STUNNED");
    }
    if bounced {
        // Right the object after the bounce since the pitch and roll may have
        // been affected: the original reads the yaw back from the matrix
        // `handleBounce` set, then zeroes pitch and roll. This is after
        // `handleBounce`'s stunned destruction test, which still saw the
        // upside-down matrix.
        let (c, s) = (bounce_matrix[0][0], bounce_matrix[1][0]);
        let yaw = iron_dunes_core::fast_math::x87_atan2(s, c);
        rotation = set_angles_yaw_roll(yaw, 0.0);
    }
    if !held {
        // setTransformMatrix with the rotation it had.
        let (c, s) = (rotation[0][0], rotation[1][0]);
        list.objects[object].rotation = Some(rotation);
        let angle = iron_dunes_core::fast_math::x87_atan2(s, c);
        set_transform(list, ctx, object, new_pos, angle)?;
        // `airborneAtEnd` is asked after the transform is set, and caches.
        list.objects[object].altitude_cache.set(Some(end_height));
    }
    if landed {
        // `doBounceSound` comes first: the client plays the bounce sound
        // an object creation list gave the object, if any.
        let id = list.objects[object].id;
        list.fx_events
            .push(crate::fx_events::FxEvent::Landed { object: id });
        // Object::onCollide with the ground: of the collide modules, only a
        // parachute acts on it.
        let o = &list.objects[object];
        let no_collisions = o.status & crate::collide::OBJECT_STATUS_NO_COLLISIONS != 0;
        if is_parachute(list, ctx, object) && o.contained_by.is_none() && !no_collisions {
            crate::parachute::on_collide_ground(list, ctx, object)?;
        }
        // `PhysicsBehavior::onCollide` with the ground tells a contained
        // object's container, so a parachute's rider that lands empties
        // and kills its chute (`ea-PhysicsUpdate.cpp:1179-1187`). The
        // container's `Object::onCollide` stops if it takes no collisions.
        let o = &list.objects[object];
        if let Some(container) = o.contained_by.filter(|_| !no_collisions) {
            let c = &list.objects[container];
            if is_parachute(list, ctx, container)
                && c.contained_by.is_none()
                && c.status & crate::collide::OBJECT_STATUS_NO_COLLISIONS == 0
            {
                crate::parachute::on_collide_ground(list, ctx, container)?;
            }
        }
        // A projectile handles the ground itself.
        if list.objects[object].status & crate::collide::OBJECT_STATUS_NO_COLLISIONS == 0 {
            if let Some(pui) = crate::projectile::pui(list, ctx, object) {
                crate::projectile::handle_collision(list, ctx, object, pui, None)?;
            }
        }
    }
    if let Some(amount) = falling_damage {
        let info = crate::body::DamageInfo {
            damage_type: iron_dunes_data::armor::DAMAGE_TYPE_NAMES
                .iter()
                .position(|&n| n == "FALLING")
                .expect("the falling damage type"),
            death_type: iron_dunes_data::armor::DEATH_NAMES
                .iter()
                .position(|&n| n == "SPLATTED")
                .expect("the splatted death type"),
            source: Some(object),
            amount,
            kill: false,
            status_type: 0,
        };
        crate::body::attempt_damage(list, ctx, object, &info)?;
        // If this killed it, SPLATTED gives it the splatted death.
        if list.objects[object].effectively_dead {
            list.objects[object].module_conditions |= crate::art::condition_bit("SPLATTED");
        }
    }
    if entered_freefall {
        crate::properties::set_disabled(list, object, DISABLED_FREEFALL_INDEX, ctx);
        list.objects[object].module_conditions |= crate::art::condition_bit("FREEFALL");
    }
    if !airborne_at_end {
        let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
            unreachable!("a physics module");
        };
        p.flags &= !IS_IN_FREEFALL;
        if list.objects[object].disabled_mask & DISABLED_FREEFALL != 0 {
            crate::properties::clear_disabled(list, object, DISABLED_FREEFALL_INDEX, ctx);
        }
        list.objects[object].module_conditions &= !crate::art::condition_bit("FREEFALL");
    }
    let o = &list.objects[object];
    // Resting on the ground, it dies, unless a living drone still crewed.
    if splat {
        let drone = kind_of!(&ctx.things.templates[o.template], "DRONE");
        let dies = !drone || o.effectively_dead || o.disabled_mask & DISABLED_UNMANNED != 0;
        if dies {
            crate::death::kill(list, ctx, object)?;
        }
    }
    // `calcSleepTime` (SLEEPY_PHYSICS), asked last: the ground collision
    // may have let a parachute's rider go, which `positionRider` lifted
    // off the ground, so he stays awake to fall (retail crafted f4: Ranger
    // 3732 lands at frame 20883 and its physics runs the next frame).
    calc_sleep_time(list, ctx, object, module)
}

/// `PhysicsBehavior::calcSleepTime` (SLEEPY_PHYSICS): forever once still,
/// unforced and unturning, on the ground layer and not above it, touching
/// nothing, after its first update; otherwise every frame.
pub(crate) fn calc_sleep_time(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let height = crate::ai::height_above_terrain(list, ctx, object)?;
    let o = &list.objects[object];
    let ModuleState::Physics(p) = &o.modules[module].state else {
        unreachable!("a physics module");
    };
    let asleep = p.vel == [0.0; 3]
        && p.accel == [0.0; 3]
        && p.flags & HAS_PITCHROLLYAW == 0
        && p.motive_force_expires <= ctx.frame
        && o.layer == LAYER_GROUND
        && height <= 0.0
        && p.current_overlap == INVALID_ID
        && p.previous_overlap == INVALID_ID
        && p.flags & UPDATE_EVER_RUN != 0;
    Ok(if asleep {
        UPDATE_SLEEP_FOREVER
    } else {
        UPDATE_SLEEP_NONE
    })
}

/// `PhysicsBehavior::resetDynamicPhysics`: still and unturning, then
/// `setWakeFrame(calcSleepTime())`. A unit roped out of a Chinook was asleep
/// at rest before it boarded; the reset is what wakes it to fall (retail
/// Golden #1, Ranger 57943 from frame 132268), and it puts a unit that is
/// now at rest on the ground to sleep.
pub(crate) fn reset_dynamic_physics(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let Some(module) = physics_module(list, ctx, object) else {
        return Ok(());
    };
    let ModuleState::Physics(physics) = &mut list.objects[object].modules[module].state else {
        return Ok(());
    };
    physics.accel = [0.0; 3];
    physics.prev_accel = [0.0; 3];
    physics.vel = [0.0; 3];
    physics.vel_mag = 0.0;
    physics.turning = 0;
    physics.yaw_rate = 0.0;
    physics.roll_rate = 0.0;
    physics.pitch_rate = 0.0;
    physics.flags &= !HAS_PITCHROLLYAW;
    let sleep = calc_sleep_time(list, ctx, object, module)?;
    let made = &list.objects[object];
    let phase =
        made.modules[module].update_phase(&ctx.things.templates[made.template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        ctx.frame,
        sleep,
        phase,
    );
    Ok(())
}

/// `PhysicsBehavior::setAngles(yaw, 0, 0)` (`ea-PhysicsUpdate.cpp:1082-1093`):
/// a fresh identity at the object's position, pre-rotated in place, set as
/// the whole transform. Unlike `setOrientation`'s cross products, the
/// pre-rotations leave a signed zero in the matrix that the transform CRC
/// sees.
pub(crate) fn set_angles_yaw(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    yaw: f32,
) -> io::Result<()> {
    let r = set_angles_yaw_roll(yaw, 0.0);
    let pos = list.objects[object].position;
    let mut m = crate::art::Matrix3D::IDENTITY;
    for (row, (rot, t)) in m.0.iter_mut().zip(r.iter().zip(pos)) {
        row[..3].copy_from_slice(rot);
        row[3] = t;
    }
    crate::object::set_transform_matrix(list, ctx, object, &m)
}

/// `Matrix3D::setAngles` with no pitch: the yaw, then a roll about the
/// local x axis. `handleBounce` uses roll zero for an upright z axis and PI
/// for one at or below zero.
fn set_angles_yaw_roll(yaw: f32, roll: f32) -> [[f32; 3]; 3] {
    // `PhysicsBehavior::setAngles`: identity, then `In_Place_Pre_Rotate_X`,
    // `_Y` and `_Z` (`reference/ea-PhysicsUpdate.cpp:1082-1093`). The
    // pre-rotations are not just algebraically equivalent: their operand
    // and signed-zero order is observable in the transform CRC, and the
    // X/Y blocks keep only `fsin` extended (the `fcos` is a `Real`).
    let mut m = crate::art::Matrix3D::IDENTITY;
    m.pre_rotate_x(-roll);
    m.pre_rotate_y(0.0);
    m.pre_rotate_z(yaw);
    let r = m.0;
    [
        [r[0][0], r[0][1], r[0][2]],
        [r[1][0], r[1][1], r[1][2]],
        [r[2][0], r[2][1], r[2][2]],
    ]
}

/// `PhysicsBehavior::testStunnedUnitForDestruction`, after its
/// `IS_STUNNED` gate: upside down, off the map, or on a cliff or in water
/// without a locomotor for that surface. No AI means the terrain checks
/// do not run.
fn stunned_unit_illegal(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    rotation: &[[f32; 3]; 3],
) -> io::Result<bool> {
    let o = &list.objects[object];
    if rotation[2][2] < 0.0 {
        return Ok(true);
    }
    if o.off_map {
        return Ok(true);
    }
    let Some(module) = ai_module(list, object) else {
        return Ok(false);
    };
    let ModuleState::Ai(state) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    let surfaces = state.locomotor_set.valid_surfaces;
    if let Some(terrain) = ctx.terrain {
        let [x, y, _] = o.position;
        if terrain.is_cliff_cell(x, y) && surfaces & surface!("CLIFF") == 0 {
            return Ok(true);
        }
        if terrain.is_underwater(x, y)? && surfaces & surface!("WATER") == 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn set_flag(p: &mut Physics, flag: u32, on: bool) {
    if on {
        p.flags |= flag;
    } else {
        p.flags &= !flag;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(m: &[[f32; 3]; 3]) -> [[u32; 3]; 3] {
        m.map(|row| row.map(f32::to_bits))
    }

    /// The rotations as they were before their products could be decided
    /// without the series: every product of the extended sine or cosine.
    fn rotate_series(m: &mut [[f32; 3]; 3], theta: f32, axis: usize) {
        let element = |c: X87Dd, a: f32, s: X87Dd, b: f32, minus: bool| {
            let first = c.mul(X87Dd::from_f64(f64::from(a)));
            let first = x87_round_to_reg24(first.hi, first.lo);
            let second = s.mul(X87Dd::from_f64(f64::from(b)));
            let second = x87_round_to_reg24(second.hi, second.lo);
            let second = if minus { -second } else { second };
            let sum = X87Dd::from_f64(first).add(X87Dd::from_f64(second));
            x87_round_to_reg24(sum.hi, sum.lo) as f32
        };
        let (s, c) = rotate_sin_cos(theta);
        for row in m {
            match axis {
                0 => {
                    let (t1, t2) = (row[1], row[2]);
                    row[1] = element(c, t1, s, t2, false);
                    row[2] = element(c, t2, s, t1, true);
                }
                1 => {
                    let (t1, t2) = (row[0], row[2]);
                    row[0] = element(c, t1, s, t2, true);
                    row[2] = element(s, t1, c, t2, false);
                }
                _ => {
                    let (t1, t2) = (row[0], row[1]);
                    row[0] = element(c, t1, s, t2, false);
                    row[1] = element(c, t2, s, t1, true);
                }
            }
        }
    }

    /// Decided products leave every rotated element as the series gives
    /// it: game-sized angles and entries, tiny ones near the bottom of the
    /// `f32` range, signed zeros and random bit patterns.
    #[test]
    fn decided_rotation_products_match_the_series() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let f = f32::from_bits;
        let specials = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            f(0x0080_0000),
            f(0x0100_0001),
            f(0x8000_0001),
        ];
        for i in 0..200_000u32 {
            let r = next();
            let theta = match i % 4 {
                0 => ((r % 2_000_000) as f32 - 1_000_000.0) * 0.000_006_3,
                1 => f(r as u32),
                2 => f(0x0236_C421 ^ (r as u32 & 0xffff)),
                _ => ((r % 4000) as f32 - 2000.0) * 0.001_57,
            };
            if !theta.is_finite() {
                continue;
            }
            let mut entry = || {
                let r = next();
                match r % 5 {
                    0 => specials[(r >> 8) as usize % specials.len()],
                    1 => f((r >> 16) as u32 & 0x87ff_ffff),
                    2 => ((r >> 8) % 20_001) as f32 / 10_000.0 - 1.0,
                    _ => ((r >> 8) % 2_000_001) as f32 / 1_000_000.0 - 1.0,
                }
            };
            let m: [[f32; 3]; 3] = [
                [entry(), entry(), entry()],
                [entry(), entry(), entry()],
                [entry(), entry(), entry()],
            ];
            let axis = (i / 4 % 3) as usize;
            let (mut got, mut want) = (m, m);
            [rotate_x, rotate_y, rotate_z][axis](&mut got, theta);
            rotate_series(&mut want, theta, axis);
            assert_eq!(bits(&got), bits(&want), "axis {axis} theta {theta:e} {m:?}");
        }
    }

    /// Replay e4-tank-2v2's scorpion 3095 at frame 15424: `Rotate_Y(+0)`
    /// on a row of (BF7F1C83, 3DAA7E68, -0) sums `+0 * t1 = -0` and
    /// `1 * -0 = -0`, and the x87 keeps the -0 (80000000 in retail's
    /// transform at 15425).
    #[test]
    fn a_rotation_by_zero_keeps_a_negative_zero() {
        let f = f32::from_bits;
        let mut m = [
            [f(0x3DAA_7E68), f(0x3F7F_1C83), 0.0],
            [f(0xBF7F_1C83), f(0x3DAA_7E68), -0.0],
            [0.0, 0.0, 1.0],
        ];
        rotate_y(&mut m, 0.0);
        assert_eq!(m[1][2].to_bits(), 0x8000_0000);
        assert_eq!(m[1][0].to_bits(), 0xBF7F_1C83);
        // +0 + +0 stays +0.
        assert_eq!(m[0][2].to_bits(), 0);
    }

    /// Replay 00-31-22's Gattling tank 9230 at frame 22228: its roll and
    /// pitch have decayed so far that `sin(pitch) * m[0][0]` is below
    /// `f32::MIN_POSITIVE`. Retail's inlined `Rotate_Y` keeps that product
    /// in a register, so m[0][2] is 01DAF2A7; rounding the product to an
    /// `f32` first gave 01DAF2A6.
    #[test]
    fn a_rotation_keeps_a_product_below_the_float_range_in_the_register() {
        let f = f32::from_bits;
        let mut m = [
            [f(0xBD95_03D8), f(0xBF7F_524A), 0.0],
            [f(0x3F7F_524A), f(0xBD95_03D8), 0.0],
            [0.0, 0.0, 1.0],
        ];
        rotate_x(&mut m, f(0x01F6_326F));
        rotate_y(&mut m, f(0x0236_C421));
        rotate_z(&mut m, f(0x02BB_9AA9));
        assert_eq!(
            bits(&m),
            [
                [0xBD95_03D8, 0xBF7F_524A, 0x01DA_F2A7],
                [0x3F7F_524A, 0xBD95_03D8, 0x023F_3D0E],
                [0x8236_C421, 0x01F6_326F, 0x3F80_0000],
            ]
        );
    }

    /// Replay Golden's radar van 9212 at frame 49264, blocked by a unit of
    /// its own formation: retail caps its speed at 55% of the closing
    /// speed, so the bumped limit scrubs its velocity to 0.0302 a frame
    /// (0.0550 without the formation factor).
    #[test]
    fn a_unit_blocked_by_its_own_formation_keeps_to_55_percent() {
        let (away, closing) = (0.057_871_41, 1.0);
        let cap = 999_999.0;
        assert_eq!(max_blocked_speed(away, closing, false, cap), away);
        assert_eq!(max_blocked_speed(away, closing, true, cap), away * 0.55);
        assert_eq!(max_blocked_speed(away, closing, true, 0.01), 0.01);
    }

    /// The same tank's roll rate at frame 22237: 00862C38 damped by the
    /// ground's 0.85 is 00720BFC once the register's 24-bit product is
    /// stored as a subnormal `Real`; a single `f32` rounding gives 00720BFD.
    #[test]
    fn damping_a_tiny_rate_rounds_in_the_register_then_on_the_store() {
        let rate = f32::from_bits(0x0086_2C38);
        let factor = 1.0 - DEFAULT_LATERAL_FRICTION;
        assert_eq!(x87_mul_store(rate, factor).to_bits(), 0x0072_0BFC);
        assert_eq!((rate * factor).to_bits(), 0x0072_0BFD);
    }

    /// Replay 15-07-24's debris 576 (frame 6731): the unrounded `FSIN` of
    /// the pitch leaves the force's z at 4157DA98, not the rounded sine's
    /// 4157DA99, which puts the debris one ulp low at frame 6740.
    #[test]
    fn a_random_force_multiplies_by_the_unrounded_sine_and_cosine() {
        let force = random_force_vector(
            f32::from_bits(0x3F04_D1A2),
            f32::from_bits(0x3F9F_1A24),
            f32::from_bits(0x4163_FEA8),
        );
        assert_eq!(
            force.map(f32::to_bits),
            [0x407E_FD7F, 0x4011_9984, 0x4157_DA98]
        );
    }

    /// Replay 15-07-24's Technical chassis 480 (frame 8813):
    /// `ApplyRandomForceNugget`'s inlined `Rotate_Y` rounds its sine to
    /// `Real`, so the force's z is 42C5FE40, one ulp under the out-of-line
    /// rotation's 42C5FE41, and the flung chassis is one ulp low at 8828.
    #[test]
    fn the_inlined_random_force_rounds_the_pitch_sine() {
        let (angle, pitch, mag) = (
            f32::from_bits(0x4099_8D93),
            f32::from_bits(0x3FBE_3326),
            f32::from_bits(0x42C6_B54E),
        );
        assert_eq!(
            random_force_vector_inlined(angle, pitch, mag).map(f32::to_bits),
            [0x3F39_7A5F, 0xC106_3CFB, 0x42C5_FE40]
        );
        assert_eq!(
            random_force_vector(angle, pitch, mag).map(f32::to_bits),
            [0x3F39_7A5F, 0xC106_3CFB, 0x42C5_FE41]
        );
    }

    /// Golden 287's first bounce, frame 1630: `setAngles`'s pre-rotation
    /// order leaves the two zero cells of the Z column positive, and the
    /// transform CRC sees the sign. The orientation is the one the
    /// oracle logs for that frame.
    #[test]
    fn bounce_righting_matches_retail_frame_1630() {
        let righted = set_angles_yaw_roll(f32::from_bits(0xBFA0_40D9), 0.0);
        assert_eq!(
            bits(&righted),
            [
                [0x3EA0_7BB2, 0x3F73_196E, 0x0000_0000],
                [0xBF73_196E, 0x3EA0_7BB2, 0x0000_0000],
                [0x0000_0000, 0x0000_0000, 0x3F80_0000],
            ]
        );
    }

    /// A braking projectile keeps its position: retail adjusts only z for
    /// a braking non-projectile, and no axis for a projectile, whose
    /// locomotor cheats it to the goal (`reference/ea-PhysicsUpdate.cpp:673-687`).
    /// 05-01-50's missiles 504/505 made the port's extra z step visible at
    /// frame 3279.
    #[test]
    fn a_braking_projectile_keeps_its_position() {
        let mut pos = [1.0, 2.0, 3.0];
        integrate_position(OBJECT_STATUS_BRAKING, true, &mut pos, [4.0, 5.0, 6.0]);
        assert_eq!(pos, [1.0, 2.0, 3.0]);

        let mut pos = [1.0, 2.0, 3.0];
        integrate_position(OBJECT_STATUS_BRAKING, false, &mut pos, [4.0, 5.0, 6.0]);
        assert_eq!(pos, [1.0, 2.0, 9.0]);

        let mut pos = [1.0, 2.0, 3.0];
        integrate_position(0, true, &mut pos, [4.0, 5.0, 6.0]);
        assert_eq!(pos, [5.0, 7.0, 9.0]);
    }

    /// The Golden Replay's debris 287 at frame 1594: the initial yaw from
    /// object creation, then the first `PhysicsBehavior::update`'s
    /// `Rotate_X`/`_Y`/`_Z`. The trig keeps its extended 64-bit
    /// significand while the products and sums round to `Real`, as the
    /// vc6 build's 24-bit precision control does (`reference/ea-matrix3d.h`,
    /// `reference/ea-PhysicsUpdate.cpp:743-751`).
    #[test]
    fn debris_rotation_matches_retail_frame_1594() {
        let c = f32::from_bits(0xBF3C_449F);
        let s = f32::from_bits(0xBF2D_77CE);
        let mut m = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
        rotate_x(&mut m, f32::from_bits(0xBF29_1549));
        rotate_y(&mut m, f32::from_bits(0x3ED6_F614));
        rotate_z(&mut m, f32::from_bits(0x3F70_84FC));
        assert_eq!(
            bits(&m),
            [
                [0xBD83_CB94, 0x3F7E_A68A, 0x3DA3_8050],
                [0xBF39_B882, 0x3C07_FB60, 0xBF30_2E02],
                [0xBF2F_6BAF, 0xBDD1_5134, 0x3F38_9AE2],
            ]
        );
    }

    /// `12-11-35`'s debris 237 against debris 234 at frame 3186: the
    /// retail `delta` and both one-unit sphere radii. The vc6 code adds
    /// `z² + y²` before `x²` (`0x5a6e6c`-`0x5a6e8c`); the written order
    /// gives `distSqr 3FBBEDB4` instead of `3FBBEDB3`, `dist 3F9B18A5`
    /// instead of `3F9B18A4`, and moves the accumulated z force by one
    /// ulp, eventually putting object 237's frame-3200 z at `42BE41BC`
    /// instead of the recorded `42BE41BD`.
    #[test]
    fn collision_distance_squared_adds_z_then_y_then_x() {
        let delta = [
            f32::from_bits(0x3F4A_D800),
            f32::from_bits(0x3F63_D000),
            f32::from_bits(0x3E61_6600),
        ];
        let dist_sqr = collision_distance_sqr_3d(delta);
        assert_eq!(dist_sqr.to_bits(), 0x3FBB_EDB3);
        let dist = dist_sqr.sqrt();
        assert_eq!(dist.to_bits(), 0x3F9B_18A4);
        let overlap = (1.0f32 + 1.0) - dist;
        assert_eq!(overlap.to_bits(), 0x3F49_CEB8);
        let factor = -overlap.min(5.0);
        assert_eq!(factor.to_bits(), 0xBF49_CEB8);
        let force = delta.map(|d| factor * d / dist);
        assert_eq!(
            force.map(f32::to_bits),
            [0xBF03_F7BB, 0xBF14_3649, 0xBE12_A439]
        );
    }
}
