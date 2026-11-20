// Based on EA's DumbProjectileBehavior.cpp, BezierSegment.cpp and
// BezFwdIterator.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `DumbProjectileBehavior`: a shell that follows a Bezier curve from its
//! launcher to its target, a step a frame, and detonates at the end of it
//! or on what it hits. Its effects are the client's.
use crate::art::Matrix3D;
use crate::body::{self, DamageInfo};
use crate::collide::OBJECT_STATUS_NO_COLLISIONS;
use crate::destroy::destroy_object;
use crate::module::ModuleState;
use crate::object::{
    set_position, set_transform_matrix, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
    LAYER_GROUND,
};
use crate::physics::{self, PROJECTILE_MODULES};
use crate::update::UPDATE_SLEEP_NONE;
use crate::weapon::{handle_projectile_detonation, should_projectile_collide_with};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{DumbProjectileBehaviorModuleData, HeightDieUpdateModuleData};
use iron_dunes_data::weapon::WeaponTemplate;
use std::f32::consts::PI;
use std::io;

/// `USUAL_TOLERANCE` of `BezierSegment::getApproximateLength`.
const USUAL_TOLERANCE: f32 = 1.0;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// `DumbProjectileBehavior`'s members.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DumbProjectile {
    pub launcher: ObjectId,
    pub victim: ObjectId,
    /// `m_detonationWeaponTmpl`'s name.
    pub detonation_weapon: Option<NameKey>,
    pub lifespan_frame: u32,
    pub flight_path: Vec<[f32; 3]>,
    pub flight_path_segments: i32,
    pub flight_path_speed: f32,
    pub flight_path_start: [f32; 3],
    pub flight_path_end: [f32; 3],
    pub current_flight_path_step: i32,
    pub extra_bonus_flags: u32,
    pub has_detonated: bool,
}

/// `MAX_PROJECTILE_STREAM`.
const MAX_PROJECTILE_STREAM: usize = 20;

/// `ProjectileStreamUpdate`'s members: a circular list of the projectiles
/// of a stream, of which the drawable draws the line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectileStream {
    pub projectiles: [ObjectId; MAX_PROJECTILE_STREAM],
    pub next_free: usize,
    pub first_valid: usize,
    pub owner: ObjectId,
    pub target_object: ObjectId,
    pub target_position: [f32; 3],
}

impl ProjectileStream {
    /// `addProjectile`: a change of target leaves a hole, to break the line.
    fn add(&mut self, source: ObjectId, new: ObjectId, victim: ObjectId, victim_pos: [f32; 3]) {
        if self.owner == INVALID_ID {
            self.owner = source;
        }
        if victim != INVALID_ID {
            if victim != self.target_object {
                self.push(INVALID_ID);
                self.target_object = victim;
            }
            self.target_position = [0.0; 3];
        } else {
            if self.target_position != victim_pos {
                self.push(INVALID_ID);
                self.target_position = victim_pos;
            }
            self.target_object = INVALID_ID;
        }
        self.push(new);
    }

    fn push(&mut self, id: ObjectId) {
        self.projectiles[self.next_free] = id;
        self.next_free = (self.next_free + 1) % MAX_PROJECTILE_STREAM;
    }
}

/// `Weapon::newProjectileFired`'s use of a `ProjectileStreamUpdate`, if the
/// stream has one (its members made as it is first told of a projectile).
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_to_stream(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    stream: usize,
    pos: [f32; 3],
    source: usize,
    projectile: usize,
    victim: Option<usize>,
    victim_pos: [f32; 3],
) -> io::Result<()> {
    let nuggets = &ctx.things.templates[list.objects[stream].template].behavior_modules;
    let module = list.objects[stream]
        .modules
        .iter()
        .position(|m| match m.kind {
            crate::module::ModuleKind::Behavior(i) => nuggets[i].name == b"ProjectileStreamUpdate",
            crate::module::ModuleKind::Helper(_) => false,
        });
    let Some(module) = module else {
        return Ok(());
    };
    set_position(list, ctx, stream, pos)?;
    let (source, projectile) = (list.objects[source].id, list.objects[projectile].id);
    let victim = victim.map_or(INVALID_ID, |v| list.objects[v].id);
    let state = &mut list.objects[stream].modules[module].state;
    if !matches!(state, ModuleState::ProjectileStream(_)) {
        *state = ModuleState::ProjectileStream(Box::default());
    }
    let ModuleState::ProjectileStream(state) = state else {
        unreachable!("a projectile stream");
    };
    state.add(source, projectile, victim, victim_pos);
    Ok(())
}

/// `ProjectileStreamUpdate::update`: projectiles gone from the front of the
/// list leave it (those gone from the middle are a break in the line), and
/// with none to watch and its owner gone, the stream goes too.
pub(crate) fn update_stream(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let ModuleState::ProjectileStream(state) = &list.objects[object].modules[module].state else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    let mut state = state.clone();
    while state.first_valid != state.next_free
        && list.find(state.projectiles[state.first_valid]).is_none()
    {
        state.first_valid = (state.first_valid + 1) % MAX_PROJECTILE_STREAM;
    }
    let dying = state.first_valid == state.next_free
        && state.owner != INVALID_ID
        && list.find(state.owner).is_none();
    list.objects[object].modules[module].state = ModuleState::ProjectileStream(state);
    if dying {
        destroy_object(list, ctx, object)?;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `Coord3D::length`.
fn length(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `Vector3::Normalize`: a zero vector stays as it is.
pub(crate) fn normalize(v: [f32; 3]) -> [f32; 3] {
    // The retail build's `Length2` evaluates z² + y² before adding x²;
    // the x87 stack order is visible in the normalized result
    // (`reference/ea-vector3.h:469-472`).
    let len2 = v[2] * v[2] + v[1] * v[1] + v[0] * v[0];
    if len2 == 0.0 {
        return v;
    }
    // `Vector3::Normalize` uses `WWMath::Inv_Sqrt`, not a hardware
    // reciprocal square root: the approximation leaves the length one ulp
    // short and the transform matrix's z axis with it
    // (`reference/ea-vector3.h:417-428`).
    let inverse = iron_dunes_core::fast_math::inv_sqrt(len2);
    v.map(|c| c * inverse)
}

/// The out-of-line `Vector3::Normalize` (0x42eaa0): `Length2` as
/// (x² + y²) + z². Copies inlined into callers such as
/// `tryToRotateVector3D` add z² + y² before x² ([`normalize`]).
pub(crate) fn normalize_out_of_line(v: [f32; 3]) -> [f32; 3] {
    let len2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len2 == 0.0 {
        return v;
    }
    let inverse = iron_dunes_core::fast_math::inv_sqrt(len2);
    v.map(|c| c * inverse)
}

/// `BezierSegment::splitSegmentAtT`, at the middle.
fn split_segment(p: &[[f32; 3]; 4]) -> ([[f32; 3]; 4], [[f32; 3]; 4]) {
    const T: f32 = 0.5;
    let along = |a: [f32; 3], b: [f32; 3]| {
        let d = sub(b, a);
        [d[0] * T + a[0], d[1] * T + a[1], d[2] * T + a[2]]
    };
    let (p0p1, p1p2, p2p3) = (along(p[0], p[1]), along(p[1], p[2]), along(p[2], p[3]));
    let (left, right) = (along(p0p1, p1p2), along(p1p2, p2p3));
    let middle = evaluate_at(p, T);
    ([p[0], p0p1, left, middle], [middle, right, p2p3, p[3]])
}

/// `D3DXVec4Transform(v, s_bezBasisMatrix)`. D3DX picks its
/// implementation by processor; with SSE it is `sse_D3DXVec4Transform`
/// (0x8de730), which sums each column as
/// `(v.x * row0 + v.y * row1) + (v.z * row2 + v.w * row3)` in single
/// precision.
fn bezier_basis_transform(v: [f32; 4]) -> [f32; 4] {
    const BASIS: [[f32; 4]; 4] = [
        [-1.0, 3.0, -3.0, 1.0],
        [3.0, -6.0, 3.0, 0.0],
        [-3.0, 3.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
    ];
    std::array::from_fn(|i| {
        (v[0] * BASIS[0][i] + v[1] * BASIS[1][i]) + (v[2] * BASIS[2][i] + v[3] * BASIS[3][i])
    })
}

/// `BezierSegment::evaluateBezSegmentAtT`.
fn evaluate_at(p: &[[f32; 3]; 4], t: f32) -> [f32; 3] {
    let result = bezier_basis_transform([t * t * t, t * t, t, 1.0]);
    let mut out = [0.0; 3];
    for (axis, o) in out.iter_mut().enumerate() {
        *o = p[0][axis] * result[0]
            + p[1][axis] * result[1]
            + p[2][axis] * result[2]
            + p[3][axis] * result[3];
    }
    out
}

/// `BezierSegment::getApproximateLength`.
fn approximate_length(p: &[[f32; 3]; 4], tolerance: f32) -> f32 {
    let length0 = length(sub(p[3], p[0]));
    let length1 = length(sub(p[1], p[0])) + length(sub(p[2], p[1])) + length(sub(p[3], p[2]));
    if length1 - length0 > tolerance {
        let (a, b) = split_segment(p);
        return approximate_length(&a, tolerance) + approximate_length(&b, tolerance);
    }
    (length0 + length1) / 2.0
}

/// `BezierSegment::getSegmentPoints`, by `BezFwdIterator`. With a single
/// step the iterator never starts, and its point is the origin.
fn segment_points(p: &[[f32; 3]; 4], steps: i32) -> Vec<[f32; 3]> {
    let mut out = Vec::with_capacity(steps.max(0) as usize);
    if steps <= 0 {
        return out;
    }
    if steps == 1 {
        out.push([0.0; 3]);
        return out;
    }
    let d = 1.0 / (steps - 1) as f32;
    let d2 = d * d;
    let d3 = d * d2;
    let (mut current, mut dq, mut ddq, mut dddq) = (p[0], [0.0; 3], [0.0; 3], [0.0; 3]);
    for axis in 0..3 {
        let [a, b, c, _] = bezier_basis_transform([p[0][axis], p[1][axis], p[2][axis], p[3][axis]]);
        // The compiled `start` (0x7ca930) adds the first two terms last to
        // first and scales `a * d3` by 6 after the product.
        let (bd2, ad3) = (b * d2, a * d3);
        dq[axis] = (c * d + bd2) + ad3;
        ddq[axis] = (bd2 + bd2) + ad3 * 6.0;
        dddq[axis] = ad3 * 6.0;
    }
    for _ in 0..steps {
        out.push(current);
        for axis in 0..3 {
            current[axis] += dq[axis];
            dq[axis] += ddq[axis];
            ddq[axis] += dddq[axis];
        }
    }
    out
}

/// `Matrix3D::buildTransformMatrix`: the x axis along a unit direction.
pub(crate) fn build_transform_matrix(pos: [f32; 3], dir: [f32; 3]) -> Matrix3D {
    let len2 = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
    let (sinp, cosp) = (dir[2], len2);
    let (siny, cosy) = if len2 != 0.0 {
        (dir[1] / len2, dir[0] / len2)
    } else {
        (0.0, 1.0)
    };
    let mut m = Matrix3D::IDENTITY;
    m.translate(pos);
    // Rotate_Z( siny, cosy ) and Rotate_Y( -sinp, cosp ).
    for row in &mut m.0 {
        let (t1, t2) = (row[0], row[1]);
        row[0] = cosy * t1 + siny * t2;
        row[1] = -siny * t1 + cosy * t2;
    }
    let s = -sinp;
    for row in &mut m.0 {
        let (t1, t2) = (row[0], row[2]);
        row[0] = cosp * t1 - s * t2;
        row[2] = s * t1 + cosp * t2;
    }
    m
}

fn dumb(list: &ObjectList, object: usize, module: usize) -> &DumbProjectile {
    let ModuleState::DumbProjectile(state) = &list.objects[object].modules[module].state else {
        unreachable!("a dumb projectile");
    };
    state
}

fn dumb_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut DumbProjectile {
    let ModuleState::DumbProjectile(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("a dumb projectile");
    };
    state
}

/// The module of the object with a `ProjectileUpdateInterface`, if any:
/// the first of its behaviors to have one.
pub(crate) fn projectile_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules.iter().position(|m| match m.kind {
        crate::module::ModuleKind::Behavior(i) => {
            PROJECTILE_MODULES.contains(&nuggets[i].name.as_slice())
        }
        crate::module::ModuleKind::Helper(_) => false,
    })
}

/// `ProjectileUpdateInterface::projectileGetLauncherID`: every projectile
/// interface answers the launcher it was fired by, `INVALID_ID` before it
/// has one. `DumbProjectileBehavior.h`, `MissileAIUpdate.h` and
/// `NeutronMissileUpdate.h` all return their `m_launcherID`, which their
/// constructors start at `INVALID_ID`; the weapon code then looks that id
/// up and treats a miss as no source, as `findObjectByID` does. A module
/// with no projectile interface has no launcher either, so it answers
/// `INVALID_ID` rather than stopping.
pub(crate) fn launcher_of(list: &ObjectList, object: usize, module: usize) -> io::Result<ObjectId> {
    match &list.objects[object].modules[module].state {
        ModuleState::DumbProjectile(state) => Ok(state.launcher),
        ModuleState::NeutronMissile(state) => Ok(state.launcher),
        _ => Ok(crate::ai::missile::launcher_of(list, object, module).unwrap_or(INVALID_ID)),
    }
}

/// `projectileLaunchAtObjectOrPosition`, with its launch transform.
#[allow(clippy::too_many_arguments)]
pub(crate) fn launch(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &DumbProjectileBehaviorModuleData,
    victim: Option<usize>,
    victim_pos: [f32; 3],
    launcher: usize,
    template: &WeaponTemplate,
    transform: &Matrix3D,
) -> io::Result<()> {
    let now = ctx.frame;
    let extra_bonus_flags = list.objects[launcher].weapon_bonus_condition;
    let launcher_id = list.objects[launcher].id;
    let victim_id = victim.map_or(INVALID_ID, |v| list.objects[v].id);
    let state = dumb_mut(list, object, module);
    state.launcher = launcher_id;
    state.extra_bonus_flags = extra_bonus_flags;
    state.victim = victim_id;
    state.detonation_weapon = Some(template.name_key);
    state.lifespan_frame = now + data.max_lifespan;
    crate::weapon::position_projectile_for_launch(list, ctx, object, launcher, transform)?;
    fire_at_object_or_position(
        list, ctx, object, module, data, victim, victim_pos, template,
    )
}

/// `projectileFireAtObjectOrPosition`: an object is aimed at at its
/// center, not the ground part.
#[allow(clippy::too_many_arguments)]
fn fire_at_object_or_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &DumbProjectileBehaviorModuleData,
    victim: Option<usize>,
    victim_pos: [f32; 3],
    template: &WeaponTemplate,
) -> io::Result<()> {
    let weapon_speed = template.weapon_speed;
    let target = victim.map_or(victim_pos, |v| physics::center_position(&list.objects[v]));
    let start = list.objects[object].position;
    let speed = if template.scale_weapon_speed {
        // Some weapons want to scale their start speed to the range.
        let (dx, dy) = (target[0] - start[0], target[1] - start[1]);
        let range = (dx * dx + dy * dy).sqrt();
        // `getMinimumAttackRange` undersizes the range by a quarter cell
        // (`RATIONALIZE_ATTACK_RANGE`); `getUnmodifiedAttackRange` does not.
        let min_range =
            (template.minimum_attack_range - crate::pathfind::PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
        let max_range = template.attack_range;
        let ratio = (range - min_range) / (max_range - min_range);
        ratio * (weapon_speed - template.min_weapon_speed) + template.min_weapon_speed
    } else {
        weapon_speed
    };
    if data.tumble_randomly {
        if let Some(p) = physics::physics_module(list, ctx, object) {
            let rates = [
                ctx.random.real_f32(-1.0 / PI, 1.0 / PI),
                ctx.random.real_f32(-1.0 / PI, 1.0 / PI),
                ctx.random.real_f32(-1.0 / PI, 1.0 / PI),
            ];
            physics::set_pitch_yaw_roll_rates(list, object, p, rates);
        }
    }
    let state = dumb_mut(list, object, module);
    state.flight_path_speed = speed;
    state.flight_path_start = start;
    state.flight_path_end = target;
    if !calc_flight_path(list, object, module, data, true) {
        // Can only fail if wildly incorrect points.
        return destroy_object(list, ctx, object);
    }
    dumb_mut(list, object, module).current_flight_path_step = 0;
    Ok(())
}

/// `calcFlightPath`'s control points: the inner two along the line from
/// the start to the end at `percent` of its length, and `height` above the
/// highest terrain between (or the ends, if higher). The inlined
/// `targetVector.Length()` sums (y² + z²) + x² in the rng build
/// (`0x659281`-`0x6592b4`), not `Coord3D::length`'s x² + y² + z²; the
/// normalized x and y are the only components used.
fn control_points(
    start: [f32; 3],
    end: [f32; 3],
    highest: f32,
    percent: [f32; 2],
    height: [f32; 2],
) -> [[f32; 3]; 4] {
    let target = sub(end, start);
    let distance = ((target[1] * target[1] + target[2] * target[2]) + target[0] * target[0]).sqrt();
    let unit = normalize(target);
    let highest = highest.max(start[2]).max(end[2]);
    let first = unit.map(|c| c * (distance * percent[0]));
    let second = unit.map(|c| c * (distance * percent[1]));
    [
        start,
        [
            first[0] + start[0],
            first[1] + start[1],
            highest + height[0],
        ],
        [
            second[0] + start[0],
            second[1] + start[1],
            highest + height[1],
        ],
        end,
    ]
}

/// `calcFlightPath`: the curve from the start to the end, its inner
/// points along the line between them and above the highest terrain
/// between (or the ends, if higher). Off the map, it fails.
fn calc_flight_path(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &DumbProjectileBehaviorModuleData,
    recalc_num_segments: bool,
) -> bool {
    let state = dumb(list, object, module);
    let (start, end, speed) = (
        state.flight_path_start,
        state.flight_path_end,
        state.flight_path_speed,
    );
    let Some(highest) = list.partition.highest_terrain_along_line(start, end) else {
        return false;
    };
    let points = control_points(
        start,
        end,
        highest,
        [data.first_percent_indent, data.second_percent_indent],
        [data.first_height, data.second_height],
    );
    let state = dumb_mut(list, object, module);
    if recalc_num_segments {
        let flight_distance = approximate_length(&points, USUAL_TOLERANCE);
        state.flight_path_segments = (flight_distance / speed).ceil() as i32;
    }
    state.flight_path = segment_points(&points, state.flight_path_segments);
    true
}

/// `projectileHandleCollision`, with `other` or (with none) the ground:
/// what it should not hit, it passes through; a garrison hit by a
/// `GarrisonHitKillCount` projectile loses that many eligible riders,
/// scored to the launcher, and the projectile is destroyed without
/// detonating; otherwise it detonates and collides no more.
pub(crate) fn handle_collision(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    other: Option<usize>,
) -> io::Result<()> {
    if let ModuleState::NeutronMissile(_) = &list.objects[object].modules[module].state {
        crate::ai::missile::neutron_collision(list, ctx, object, module, other)?;
        return Ok(());
    }
    if crate::ai::missile::launcher_of(list, object, module).is_some() {
        return crate::ai::missile::handle_collision(list, ctx, object, module, other);
    }
    let ModuleState::DumbProjectile(state) = &list.objects[object].modules[module].state else {
        // `pui` returns only the three projectile interfaces. Neutron and
        // missile states were dispatched above, so a projectile interface
        // module is a dumb projectile here.
        unreachable!("a projectile interface module");
    };
    if let Some(other) = other {
        let (launcher, victim, weapon) = (state.launcher, state.victim, state.detonation_weapon);
        let launcher = list.find(launcher);
        let weapon = weapon.and_then(|k| ctx.weapons.get(k));
        // `reference/ea-DumbProjectileBehavior.cpp:476` dereferences
        // `m_detonationWeaponTmpl` to ask the weapon's collide mask. A
        // visible payload fired through `DeliverPayloadAIUpdate.cpp:874`'s
        // fire-only entry point keeps the constructor's null weapon
        // (`DumbProjectileBehavior.cpp:118`), so retail has no defined
        // behavior here: it crashes. Stop by name instead of panicking.
        let Some(weapon) = weapon else {
            return Err(unsupported(
                "a projectile collision with no detonation weapon is not ported",
            ));
        };
        if !should_projectile_collide_with(list, ctx, weapon, launcher, object, other, victim)? {
            return Ok(());
        }
        let Some(iron_dunes_data::module::ModuleData::DumbProjectileBehavior(d)) =
            crate::upgrade::module_data(list, ctx, object, module)
        else {
            unreachable!("a dumb projectile's data");
        };
        let (count, required, forbidden) = (
            d.garrison_hit_kill_count as usize,
            d.garrison_hit_kill_kind_of,
            d.garrison_hit_kill_kind_of_not,
        );
        if clear_garrison(
            list, ctx, object, launcher, other, count, required, forbidden,
        )? {
            // `DumbProjectileBehavior`'s `recordClearedGarrisonedBuilding()`
            // for the projectile's player (the missile's branch has none).
            let player = crate::upgrade::controlling_player(list, ctx, object);
            if let Some(stats) = crate::academy::stats(ctx, player) {
                stats.cleared_garrisoned_buildings += 1;
            }
            return Ok(());
        }
    }
    detonate(list, ctx, object, module)?;
    list.objects[object].status |= OBJECT_STATUS_NO_COLLISIONS;
    Ok(())
}

/// `DumbProjectileBehavior::projectileHandleCollision` and
/// `MissileAIUpdate::projectileHandleCollision`'s shared garrison branch:
/// a `GarrisonHitKillCount` projectile that hits a garrisonable building
/// holding riders kills up to that many of them, first to last, that are
/// not already dying and that pass `isKindOfMulti` of the required and
/// forbidden kinds. The launcher is scored for each. With any killed, the
/// projectile is destroyed where it is rather than detonating (the
/// clearance FX is the client's). Both behaviors pass their own data, so their contained
/// order and arithmetic stay identical.
#[allow(clippy::too_many_arguments)]
pub(crate) fn clear_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    launcher: Option<usize>,
    other: usize,
    count: usize,
    required: u128,
    forbidden: u128,
) -> io::Result<bool> {
    if count == 0 {
        return Ok(false);
    }
    // `isGarrisonable` and `isImmuneToClearBuildingAttacks`: only a
    // `GarrisonContain` is garrisonable without being immune (an overlord's
    // redirected container keeps `OpenContain`'s immunity).
    let Some(iron_dunes_data::module::ModuleData::GarrisonContain(d)) =
        crate::contain::contain_module_data(list, ctx, other)
    else {
        return Ok(false);
    };
    if d.immune_to_clear_building_attacks {
        return Ok(false);
    }
    let riders = crate::ai::group::rider_list(list, ctx, other);
    if riders.is_empty() {
        return Ok(false);
    }
    let mut killed = 0;
    for rider in riders {
        if killed >= count {
            break;
        }
        let kind_of = ctx.things.templates[list.objects[rider].template].kind_of;
        if list.objects[rider].effectively_dead
            || kind_of & required != required
            || kind_of & forbidden != 0
        {
            continue;
        }
        if let Some(launcher) = launcher {
            crate::death::score_the_kill(list, ctx, launcher, rider)?;
        }
        crate::death::kill(list, ctx, rider)?;
        killed += 1;
    }
    if killed > 0 {
        crate::destroy::destroy_object(list, ctx, object)?;
        return Ok(true);
    }
    Ok(false)
}

/// `detonate`: once, the detonation weapon's shot where it is, and it is
/// gone, by a kill if it says so, as it is if it has no weapon.
fn detonate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let state = dumb(list, object, module);
    if state.has_detonated {
        return Ok(());
    }
    let (weapon, extra) = (state.detonation_weapon, state.extra_bonus_flags);
    let data = crate::upgrade::module_data(list, ctx, object, module);
    let Some(iron_dunes_data::module::ModuleData::DumbProjectileBehavior(data)) = data else {
        unreachable!("a dumb projectile's data");
    };
    let calls_kill = data.detonate_calls_kill;
    let weapon = weapon.and_then(|k| ctx.weapons.get(k));
    if let Some(weapon) = weapon {
        let pos = list.objects[object].position;
        handle_projectile_detonation(list, ctx, weapon, object, pos, extra, true)?;
        if calls_kill {
            detonated_damage(list, ctx, object)?;
        } else {
            destroy_object(list, ctx, object)?;
        }
    } else {
        detonated_damage(list, ctx, object)?;
    }
    dumb_mut(list, object, module).has_detonated = true;
    Ok(())
}

/// A kill done by hand, so as to give `DEATH_DETONATED`.
pub(crate) fn detonated_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let name = |names: &[&str], wanted: &str| {
        names
            .iter()
            .position(|&n| n == wanted)
            .expect("a known name")
    };
    let info = DamageInfo {
        damage_type: name(&DAMAGE_TYPE_NAMES, "UNRESISTABLE"),
        death_type: name(&DEATH_NAMES, "DETONATED"),
        kill: false,
        source: None,
        amount: body::max_health(&list.objects[object]),
        status_type: 0,
    };
    body::attempt_damage(list, ctx, object, &info)
}

/// `DumbProjectileBehavior::update`: its time up or the path walked, it
/// detonates; following a victim shifts the end of the path by at most
/// the module's rate; otherwise it is put on the next step, facing along
/// the path if it should be. Ending under a bridge from above it detonates
/// on the bridge.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &DumbProjectileBehaviorModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    let state = dumb(list, object, module);
    if state.lifespan_frame != 0 && now >= state.lifespan_frame {
        detonate(list, ctx, object, module)?;
        return Ok(UPDATE_SLEEP_NONE);
    }
    if state.current_flight_path_step as usize >= state.flight_path.len() {
        detonate(list, ctx, object, module)?;
        return Ok(UPDATE_SLEEP_NONE);
    }
    if state.victim != INVALID_ID && data.flight_path_adjust_dist_per_frame > 0.0 {
        if let Some(victim) = list.find(state.victim) {
            let new_pos = physics::center_position(&list.objects[victim]);
            let delta = sub(new_pos, state.flight_path_end);
            // Retail (VA 0x6598ed-0x65995e) sums the squares z first and x
            // last, and its inlined `Coord3D::normalize` divides by the
            // square root of that same sum.
            let moved_sqr = (delta[2] * delta[2] + delta[1] * delta[1]) + delta[0] * delta[0];
            if moved_sqr > 0.1 {
                let moved = moved_sqr.sqrt().min(data.flight_path_adjust_dist_per_frame);
                // `Coord3D::normalize`: over the square root, not
                // `Vector3`'s inverse square root.
                let len = moved_sqr.sqrt();
                let delta = if len != 0.0 {
                    delta.map(|c| c / len)
                } else {
                    delta
                };
                let state = dumb_mut(list, object, module);
                for (end, d) in state.flight_path_end.iter_mut().zip(delta) {
                    *end += moved * d;
                }
                if !calc_flight_path(list, object, module, data, false) {
                    detonate(list, ctx, object, module)?;
                    return Ok(UPDATE_SLEEP_NONE);
                }
            }
        }
    }
    let state = dumb(list, object, module);
    let step = state.current_flight_path_step as usize;
    let mut flight_step = state.flight_path[step];
    if data.orient_to_flight_path && !data.tumble_randomly {
        let (previous, current) = if step > 0 {
            (state.flight_path[step - 1], flight_step)
        } else if state.flight_path.len() >= 2 {
            (state.flight_path[0], state.flight_path[1])
        } else {
            flight_step = state.flight_path_end;
            (state.flight_path_start, state.flight_path_end)
        };
        let dir = normalize(sub(current, previous));
        let m = build_transform_matrix(flight_step, dir);
        set_transform_matrix(list, ctx, object, &m)?;
    } else {
        set_position(list, ctx, object, flight_step)?;
    }
    let old_layer = list.objects[object].layer;
    let pos = list.objects[object].position;
    let new_layer = crate::ai::highest_layer_for_destination(list, ctx, pos)?;
    list.objects[object].layer = new_layer;
    if old_layer != LAYER_GROUND && new_layer == LAYER_GROUND {
        let tmp = [pos[0], pos[1], 9999.0];
        if crate::ai::highest_layer_for_destination(list, ctx, tmp)? == old_layer {
            // Ensure it is slightly above the bridge, to account for fudge
            // and sloppy art.
            const FUDGE: f32 = 2.0;
            let z = crate::ai::layer_height(list, ctx, tmp[0], tmp[1], old_layer)? + FUDGE;
            set_position(list, ctx, object, [tmp[0], tmp[1], z])?;
            detonate(list, ctx, object, module)?;
            return Ok(UPDATE_SLEEP_NONE);
        }
    }
    dumb_mut(list, object, module).current_flight_path_step += 1;
    Ok(UPDATE_SLEEP_NONE)
}

/// Whether the object is one that `getPui` finds: a projectile with a
/// module of the interface. `PhysicsBehavior::onCollide` hands those their
/// own collisions.
pub(crate) fn pui(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<usize> {
    if !kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "PROJECTILE"
    ) {
        return None;
    }
    projectile_module(list, ctx, object)
}

/// `HeightDieUpdate`'s members: the first frame it may die, the position it
/// had the frame before, and whether it has died.
#[derive(Debug, Clone, PartialEq)]
pub struct HeightDieState {
    pub earliest_death_frame: u32,
    pub last_position: [f32; 3],
    pub has_died: bool,
}

impl Default for HeightDieState {
    /// `HeightDieUpdate::HeightDieUpdate`: no timer yet (the update starts
    /// it from `InitialDelay`), a position below any map (so a first frame
    /// is never "moving down"), and alive.
    fn default() -> Self {
        Self {
            earliest_death_frame: u32::MAX,
            last_position: [-1.0; 3],
            has_died: false,
        }
    }
}

/// `HeightDieUpdate::update`: after its initial delay and outside a
/// container, it dies once it is below the target height: the ground, the
/// highest layer under it (when structures count) or the tallest structure
/// in its bounding sphere, plus the data's target height. The tallest
/// structure replaces the data's height when it is taller. The object is
/// snapped to the ground first when asked or when it is underground.
/// `DestroyAttachedParticlesAtHeight` is a client effect and is left out.
pub fn height_die_update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &HeightDieUpdateModuleData,
    state: &mut HeightDieState,
) -> io::Result<u32> {
    let now = ctx.frame;
    if state.earliest_death_frame == u32::MAX {
        state.earliest_death_frame = now.wrapping_add(data.initial_delay);
    }
    if state.earliest_death_frame > now {
        return Ok(UPDATE_SLEEP_NONE);
    }

    // Contained objects, such as a transport's passengers, do nothing but
    // remember where they are.
    if list.objects[object].contained_by.is_some() {
        state.last_position = list.objects[object].position;
        return Ok(UPDATE_SLEEP_NONE);
    }

    let pos = list.objects[object].position;
    let mut direction_ok = true;
    if !state.has_died {
        if data.only_when_moving_down && pos[2] >= state.last_position[2] {
            direction_ok = false;
        }

        let mut terrain_height = crate::terrain::ground_height(ctx.terrain, pos[0], pos[1]);
        if data.target_height_includes_structures {
            let layer = crate::ai::highest_layer_for_destination(list, ctx, pos)?;
            if layer != LAYER_GROUND {
                // `getLayerHeight` defaults to clipping to the layer.
                let layer_height = crate::ai::clipped_layer_height(
                    &list.bridges,
                    &list.pathfinder,
                    ctx,
                    pos[0],
                    pos[1],
                    layer,
                )?;
                if layer_height > terrain_height {
                    terrain_height = layer_height;
                }
            }
        }

        let mut target_height = terrain_height + data.target_height_above_terrain;
        if data.target_height_includes_structures {
            // The original's filter takes every STRUCTURE in the object's
            // bounding sphere, itself included, and keeps the tallest.
            let range = crate::minefield::bounding_circle_radius(&list.objects[object].geometry);
            let structures = crate::partition::objects_in_range(
                list,
                object,
                range,
                crate::partition::DistanceCalc::BoundingSphere3d,
                |other| {
                    Ok(kind_of!(
                        &ctx.things.templates[list.objects[other].template],
                        "STRUCTURE"
                    ))
                },
            )?;
            let mut tallest_height = 0.0;
            for structure in structures {
                if structure == object {
                    continue;
                }
                let this_height =
                    crate::collide::max_height_above_position(&list.objects[structure].geometry);
                if this_height > tallest_height {
                    tallest_height = this_height;
                }
            }
            if tallest_height > data.target_height_above_terrain {
                target_height = tallest_height + terrain_height;
            }
        }

        if pos[2] < target_height && direction_ok {
            if data.snap_to_ground_on_death || pos[2] < terrain_height {
                set_position(list, ctx, object, [pos[0], pos[1], terrain_height])?;
            }
            crate::death::kill(list, ctx, object)?;
            state.has_died = true;
        }
    }

    // In the original `pos` points into the object, so a snap above is the
    // last position too.
    state.last_position = list.objects[object].position;
    Ok(UPDATE_SLEEP_NONE)
}

/// `HeightDieUpdate::update` from its module's state.
pub(crate) fn update_height_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &HeightDieUpdateModuleData,
) -> io::Result<u32> {
    let mut state = match &list.objects[object].modules[module].state {
        ModuleState::HeightDie(state) => state.clone(),
        _ => return Err(unsupported("a HeightDieUpdate module")),
    };
    let result = height_die_update(list, ctx, object, data, &mut state);
    list.objects[object].modules[module].state = ModuleState::HeightDie(state);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `sse_D3DXVec4Transform` adds the first two and the last two
    /// products before the pair; summed left to right, the first basis
    /// coefficient is one ulp further from zero (0xC3C7ED68).
    #[test]
    fn bezier_basis_sums_its_products_in_pairs() {
        let v = [0xC4CB_6DA7, 0x4526_F9FD, 0x4516_8909, 0xC530_075D].map(f32::from_bits);
        assert_eq!(bezier_basis_transform(v)[0].to_bits(), 0xC3C7_ED60);
    }

    /// 00-41-30 `ScorpionTankShell` 2886, fired at frame 12408 (50% and
    /// 90% indents, heights 10). The rng oracle's matrices for frames
    /// 12410, 12412 and 12413 put the shell at these flight path points;
    /// with the distance summed x² + y² + z², each y is one or two ulps
    /// lower (`0x4487F229`, `0x4486FFB1`, `0x44868FF6`).
    #[test]
    fn a_shells_control_points_measure_the_distance_y_and_z_first() {
        let start = [0x44D2_0A57, 0x4488_7370, 0x418B_E62E].map(f32::from_bits);
        let end = [0x44BE_A87F, 0x4484_56B7, 0x4170_0000].map(f32::from_bits);
        let points = control_points(start, end, start[2], [0.5, 0.9], [10.0, 10.0]);
        let path = segment_points(&points, 13);
        assert_eq!(path.len(), 13);
        let bits = |p: [f32; 3]| p.map(f32::to_bits);
        assert_eq!(bits(path[0]), [0x44D2_0A57, 0x4488_7370, 0x418B_E62E]);
        assert_eq!(bits(path[1]), [0x44CF_A905, 0x4487_F22A, 0x419E_3890]);
        assert_eq!(bits(path[3]), [0x44CB_3230, 0x4486_FFB3, 0x41B8_9694]);
        assert_eq!(bits(path[4]), [0x44C9_2391, 0x4486_8FF8, 0x41C0_7ED5]);
    }

    /// 05-01-50 object 517's launch transform at frame 3396. The oracle
    /// prints the 3x4 `Matrix3D`; the x axis is the normalized launch
    /// direction and the last column the position.
    #[test]
    fn missile_launch_transform_matches_retail_frame_3396() {
        let pos = [
            f32::from_bits(0x44CB_C0DB),
            f32::from_bits(0x44E5_D3C4),
            f32::from_bits(0x4172_A548),
        ];
        let dir = [
            f32::from_bits(0xBF15_76C9),
            f32::from_bits(0xBF4F_D672),
            0.0,
        ];
        let matrix = build_transform_matrix(pos, dir);
        assert_eq!(
            matrix.0.map(|row| row.map(f32::to_bits)),
            [
                [0xBF15_76C9, 0x3F4F_D674, 0x0000_0000, 0x44CB_C0DB],
                [0xBF4F_D672, 0xBF15_76CA, 0x0000_0000, 0x44E5_D3C4],
                [0x0000_0000, 0x0000_0000, 0x3F7F_FFFE, 0x4172_A548],
            ]
        );
    }
}
