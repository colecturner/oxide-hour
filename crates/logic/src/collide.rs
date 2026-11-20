// Based on EA's PartitionManager.cpp, Geometry.cpp, Object.cpp and the
// collide modules' headers; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Collisions between the objects the partition finds sharing cells: the
//! original's tests of one geometry against another, which also give
//! where they touch and the normal from the first to the second, and
//! `Object::onCollide`, which hands the collision to each collide module.
use crate::contain::relationship;
use crate::death::status_bit;
use crate::game_logic::is_kind_of;
use crate::module::{CommandSource, ModuleKind, ModuleState};
use crate::object::{
    find_weapon_template_set, set_orientation, set_position, NewObjectContext, ObjectList,
};
use crate::player::{PlayerType, Relationship};
use crate::terrain::ground_height;
use crate::upgrade::controlling_player;
use oxide_hour_data::module::{
    CrateCollideModuleData, HijackerUpdateModuleData, ModuleData, MODULEINTERFACE_COLLIDE,
};
use oxide_hour_data::science::SCIENCE_INVALID;
use oxide_hour_data::thing::{ARMOR_SET_NAMES, WEAPON_SET_NAMES};
use oxide_hour_data::weapon::WeaponTemplate;
/// `LEVEL_LAST`, heroic.
const LEVEL_LAST: usize = 3;
/// `DISABLED_HACKED`, the second entry of `DISABLED_NAMES`.
const DISABLED_HACKED: usize = 1;
use oxide_hour_data::thing::GeometryInfo;
use std::io;

/// `OBJECT_STATUS_NO_COLLISIONS`.
pub(crate) const OBJECT_STATUS_NO_COLLISIONS: u128 = 1 << 5;

const SPHERE: usize = 0;
const CYLINDER: usize = 1;

fn sqr(f: f32) -> f32 {
    f * f
}

/// `a < b` as retail compiles it: `fcomp b; fnstsw ax; test ah,0x1; je
/// skip`. The body runs on C0, which an unordered (NaN) compare also sets.
fn x87_lt_or_unordered(a: f32, b: f32) -> bool {
    !matches!(
        a.partial_cmp(&b),
        Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
    )
}

/// `a <= b` as retail compiles it: `fcomp b; fnstsw ax; test ah,0x41; je
/// skip`. The body runs on C0 or C3, which an unordered (NaN) compare sets.
fn x87_le_or_unordered(a: f32, b: f32) -> bool {
    a.partial_cmp(&b) != Some(std::cmp::Ordering::Greater)
}

/// `CollideInfo`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollideInfo {
    pub position: [f32; 3],
    pub geom: GeometryInfo,
    pub angle: f32,
}

/// `CollideLocAndNormal`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CollideLocAndNormal {
    pub loc: [f32; 3],
    pub normal: [f32; 3],
}

/// `HijackerUpdate`'s state: `m_targetID`, `m_ejectPos`, `m_update`,
/// `m_isInVehicle` and `m_wasTargetAirborne`, all clear from the
/// constructor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HijackerRide {
    /// `m_targetID`, `INVALID_ID` when not riding.
    pub target: crate::object::ObjectId,
    /// `m_ejectPos`: the target's position at the last update.
    pub eject_pos: [f32; 3],
    /// `m_update`.
    pub update: bool,
    /// `m_isInVehicle`.
    pub is_in_vehicle: bool,
    /// `m_wasTargetAirborne`.
    pub was_target_airborne: bool,
}

/// `GeometryInfo::getMaxHeightAbovePosition`.
pub fn max_height_above_position(geom: &GeometryInfo) -> f32 {
    if geom.geometry_type == SPHERE {
        geom.major_radius
    } else {
        geom.height
    }
}

/// `GeometryInfo::getMaxHeightBelowPosition`.
pub fn max_height_below_position(geom: &GeometryInfo) -> f32 {
    if geom.geometry_type == SPHERE {
        geom.major_radius
    } else {
        0.0
    }
}

/// `Coord3D::normalize`: unchanged when of no length.
fn normalize(v: &mut [f32; 3]) {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len != 0.0 {
        for c in v {
            *c /= len;
        }
    }
}

/// `flipCoord3D`.
fn flip(v: &mut [f32; 3]) {
    for c in v {
        *c = -*c;
    }
}

/// `vecDiff_2D` of `b` from `a`.
fn diff_2d(a: &[f32; 3], b: &[f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], 0.0]
}

/// `rectToFourPoints`: the box's corners. Retail (`0x51a520`) stores the
/// cosine as a `Real` but multiplies the sine straight off the x87 stack,
/// unrounded, and adds two of the corners in its own order.
fn rect_to_four_points(a: &CollideInfo) -> [[f32; 2]; 4] {
    use oxide_hour_core::fast_math::{x87_cos, X87SinCosExt};
    let c = x87_cos(a.angle);
    let s = X87SinCosExt::new(a.angle);
    let exc = a.geom.major_radius * c;
    let eyc = a.geom.minor_radius * c;
    let exs = s.mul_sin(a.geom.major_radius);
    let eys = s.mul_sin(a.geom.minor_radius);
    let [x, y, _] = a.position;
    [
        [x - exc - eys, eyc + y - exs],
        [exc + x - eys, exs + eyc + y],
        [x - exc + eys, y - eyc - exs],
        [eys + x + exc, y - eyc + exs],
    ]
}

/// `testRotatedPointsAgainstRect`: the points inside the rect (a sphere's
/// minor radius is its major) join the average.
fn test_rotated_points_against_rect(
    pts: &[[f32; 2]; 4],
    a: &CollideInfo,
    avg: &mut [f32; 2],
    total: &mut i32,
) {
    let major = a.geom.major_radius;
    let minor = if a.geom.geometry_type == SPHERE {
        a.geom.major_radius
    } else {
        a.geom.minor_radius
    };
    // Retail (`0x51a460`) stores the cosine as a `Real` but keeps the
    // sine on the x87 stack, unrounded, for both products.
    let c = oxide_hour_core::fast_math::x87_cos(-a.angle);
    let s = oxide_hour_core::fast_math::X87SinCosExt::new(-a.angle);
    let mul_s = |v: f32| s.mul_sin(v);
    for pt in pts {
        let x = pt[0] - a.position[0];
        let y = pt[1] - a.position[1];
        let x_new = (x * c - mul_s(y)).abs();
        let y_new = (mul_s(x) + y * c).abs();
        // Both compares are `test ah,0x41; je skip` (rng 0x51a52f,
        // 0x51a548): a NaN radius, from a sphere's slice taken just past its
        // edge, takes every point.
        if x87_le_or_unordered(x_new, major) && x87_le_or_unordered(y_new, minor) {
            avg[0] += pt[0];
            avg[1] += pt[1];
            *total += 1;
        }
    }
}

type XyProc = fn(&CollideInfo, &CollideInfo, &mut CollideLocAndNormal) -> bool;

/// `xy_collideTest_Rect_Rect`: whether a corner of either is inside the
/// other; the location is the corners' average, the normal center to
/// center.
fn xy_rect_rect(a: &CollideInfo, b: &CollideInfo, cinfo: &mut CollideLocAndNormal) -> bool {
    let mut avg = [0.0; 2];
    let mut total = 0;
    test_rotated_points_against_rect(&rect_to_four_points(a), b, &mut avg, &mut total);
    test_rotated_points_against_rect(&rect_to_four_points(b), a, &mut avg, &mut total);
    if total == 0 {
        return false;
    }
    cinfo.loc = [
        avg[0] / total as f32,
        avg[1] / total as f32,
        (a.position[2] + b.position[2]) * 0.5,
    ];
    cinfo.normal = diff_2d(&b.position, &a.position);
    normalize(&mut cinfo.normal);
    true
}

/// `xy_collideTest_Rect_Circle`: the circle as a square.
fn xy_rect_circle(a: &CollideInfo, b: &CollideInfo, cinfo: &mut CollideLocAndNormal) -> bool {
    let mut square = *b;
    square.geom.minor_radius = square.geom.major_radius;
    xy_rect_rect(a, &square, cinfo)
}

/// `xy_collideTest_Circle_Rect`.
fn xy_circle_rect(a: &CollideInfo, b: &CollideInfo, cinfo: &mut CollideLocAndNormal) -> bool {
    let result = xy_rect_circle(b, a, cinfo);
    flip(&mut cinfo.normal);
    result
}

/// `xy_collideTest_Circle_Circle`.
fn xy_circle_circle(a: &CollideInfo, b: &CollideInfo, cinfo: &mut CollideLocAndNormal) -> bool {
    let diff = diff_2d(&b.position, &a.position);
    let dist_sqr = sqr(diff[0]) + sqr(diff[1]);
    if dist_sqr > sqr(a.geom.major_radius + b.geom.major_radius) {
        return false;
    }
    cinfo.normal = diff;
    normalize(&mut cinfo.normal);
    cinfo.loc = project(a.position, &cinfo.normal, a.geom.major_radius);
    true
}

/// `projectCoord3D`.
fn project(mut p: [f32; 3], dir: &[f32; 3], dist: f32) -> [f32; 3] {
    for i in 0..3 {
        p[i] += dir[i] * dist;
    }
    p
}

/// `z_collideTest_Sphere_Nonsphere`: side on when the sphere's center is
/// within the other's height, else the slice of the sphere at its bottom
/// or top.
fn z_sphere_nonsphere(
    xy: XyProc,
    a: &CollideInfo,
    b: &CollideInfo,
    cinfo: &mut CollideLocAndNormal,
) -> bool {
    let az = a.position[2];
    let b_bot = b.position[2];
    let b_top = b.position[2] + max_height_above_position(&b.geom);
    if az >= b_bot && az <= b_top {
        if xy(a, b, cinfo) {
            cinfo.loc[2] = az;
            return true;
        }
        return false;
    }
    let slice_at = |z: f32| {
        let mut amod = *a;
        amod.position[2] = z;
        amod.geom.major_radius = (sqr(a.geom.major_radius) - sqr(z - az)).sqrt();
        amod
    };
    // Retail (or8 0x519fe5-0x51a104, rng +0x60) tests `az < b_bot` with `test ah,0x1;
    // je` and `az - r <= b_top` below with `test ah,0x41; je`, so an
    // unordered compare passes both; the others fail on one, as Rust's do.
    // When `az + r` rounds to `b_bot`, the slice's radius is `fsqrt` of a
    // negative, NaN, and the 2D test takes the NaN as touching.
    if x87_lt_or_unordered(az, b_bot) && az + a.geom.major_radius >= b_bot {
        return xy(&slice_at(b_bot), b, cinfo);
    }
    if az > b_top && x87_le_or_unordered(az - a.geom.major_radius, b_top) {
        return xy(&slice_at(b_top), b, cinfo);
    }
    false
}

/// `z_collideTest_Nonsphere_Nonsphere`: objects closer than the smallest
/// radius collide without the 2D test.
fn z_nonsphere_nonsphere(
    xy: XyProc,
    a: &CollideInfo,
    b: &CollideInfo,
    cinfo: &mut CollideLocAndNormal,
) -> bool {
    let d_sqr = sqr(a.position[0] - b.position[0]) + sqr(a.position[1] - b.position[1]);
    let min_radius = a
        .geom
        .major_radius
        .min(a.geom.minor_radius)
        .min(b.geom.major_radius)
        .min(b.geom.minor_radius);
    let close_enough = sqr(min_radius) > d_sqr;
    if !(close_enough || xy(a, b, cinfo)) {
        return false;
    }
    cinfo.loc[2] = if b.position[2] > a.position[2] {
        (b.position[2] + a.position[2] + max_height_above_position(&a.geom)) * 0.5
    } else {
        (a.position[2] + b.position[2] + max_height_above_position(&b.geom)) * 0.5
    };
    true
}

/// `collideTest_Sphere_Sphere`.
fn sphere_sphere(a: &CollideInfo, b: &CollideInfo, cinfo: &mut CollideLocAndNormal) -> bool {
    let diff = [
        b.position[0] - a.position[0],
        b.position[1] - a.position[1],
        b.position[2] - a.position[2],
    ];
    let dist_sqr = sqr(diff[0]) + sqr(diff[1]) + sqr(diff[2]);
    if dist_sqr > sqr(a.geom.major_radius + b.geom.major_radius) {
        return false;
    }
    cinfo.normal = diff;
    normalize(&mut cinfo.normal);
    cinfo.loc = project(a.position, &cinfo.normal, a.geom.major_radius);
    true
}

/// `theCollideTestProcs`, by the two geometries: a sphere against
/// another shape is tested from the sphere, its normal flipped back.
/// The location and normal are left as far as the test got when there is
/// no collision.
pub fn collide_test(a: &CollideInfo, b: &CollideInfo, cinfo: &mut CollideLocAndNormal) -> bool {
    let flipped = |xy: XyProc, cinfo: &mut CollideLocAndNormal| {
        let result = z_sphere_nonsphere(xy, b, a, cinfo);
        flip(&mut cinfo.normal);
        result
    };
    match (a.geom.geometry_type, b.geom.geometry_type) {
        (SPHERE, SPHERE) => sphere_sphere(a, b, cinfo),
        (SPHERE, CYLINDER) => z_sphere_nonsphere(xy_circle_circle, a, b, cinfo),
        (SPHERE, _) => z_sphere_nonsphere(xy_circle_rect, a, b, cinfo),
        (CYLINDER, SPHERE) => flipped(xy_circle_circle, cinfo),
        (CYLINDER, CYLINDER) => z_nonsphere_nonsphere(xy_circle_circle, a, b, cinfo),
        (CYLINDER, _) => z_nonsphere_nonsphere(xy_circle_rect, a, b, cinfo),
        (_, SPHERE) => flipped(xy_circle_rect, cinfo),
        (_, CYLINDER) => z_nonsphere_nonsphere(xy_rect_circle, a, b, cinfo),
        _ => z_nonsphere_nonsphere(xy_rect_rect, a, b, cinfo),
    }
}

/// `PartitionData::collidesWith`: neither is `NO_COLLIDE`, their heights
/// overlap, and their geometries collide.
pub(crate) fn collides_with(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    a: usize,
    b: usize,
    cinfo: &mut CollideLocAndNormal,
) -> bool {
    let info = |i: usize| {
        let o = &list.objects[i];
        CollideInfo {
            position: o.position,
            geom: o.geometry,
            angle: o.orientation,
        }
    };
    let kind = |i: usize| &ctx.things.templates[list.objects[i].template];
    if kind_of!(kind(a), "NO_COLLIDE") || kind_of!(kind(b), "NO_COLLIDE") {
        return false;
    }
    let (a, b) = (info(a), info(b));
    let top = |i: &CollideInfo| i.position[2] + max_height_above_position(&i.geom);
    let bot = |i: &CollideInfo| i.position[2] - max_height_below_position(&i.geom);
    top(&a) >= bot(&b) && bot(&a) <= top(&b) && collide_test(&a, &b, cinfo)
}

/// `PartitionManager::geomCollidesWithGeom`: the heights overlap (from
/// each position up), and the geometries collide.
pub fn geom_collides_with_geom(a: &CollideInfo, b: &CollideInfo) -> bool {
    let a_top = a.position[2] + max_height_above_position(&a.geom);
    let b_top = b.position[2] + max_height_above_position(&b.geom);
    a_top >= b.position[2]
        && a.position[2] <= b_top
        && collide_test(a, b, &mut CollideLocAndNormal::default())
}

/// `HUGE_DAMAGE_AMOUNT`, to make sure it dies.
pub(crate) const HUGE_DAMAGE_AMOUNT: f32 = 999_999.0;

/// `Object::findSpecialAbilityUpdate`, for the powers whose update module is
/// `SpecialAbilityUpdate`: the first such module whose special power template
/// resolves to the wanted `SpecialPowerType`.
fn find_special_ability_update(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &str,
) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&module| {
        let Some(ModuleData::SpecialAbilityUpdate(data)) =
            crate::upgrade::module_data(list, ctx, object, module)
        else {
            return false;
        };
        data.special_power
            .as_deref()
            .and_then(|name| ctx.special_powers.find(name))
            .is_some_and(|template| {
                oxide_hour_data::special_power::SPECIAL_POWER_NAMES[template.power_type] == power
            })
    })
}

/// `SquishCollide::onCollide`: a crusher with physics that does not take
/// the object as an ally, touching its center (a radius of 1), squishes
/// it if moving toward it. One that is targeting the crusher is spared
/// while it hijacks the crusher or has an active tank-hunter TNT attack;
/// a squished undetected defector is given away.
fn squish_collide(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<()> {
    let them = &list.objects[other];
    let after_it = crate::pathfind::ai_module(list, object)
        .is_some_and(|module| crate::ai::attack::goal_object(list, object, module) == them.id);
    if after_it {
        let nuggets = &ctx.things.templates[list.objects[object].template].behavior_modules;
        if nuggets.iter().any(|b| b.name == b"HijackerUpdate") {
            return Ok(());
        }
        let tnt_active =
            find_special_ability_update(list, ctx, object, "SPECIAL_TANKHUNTER_TNT_ATTACK")
                .is_some_and(|module| {
                    matches!(
                        &list.objects[object].modules[module].state,
                        ModuleState::SpecialAbility(state) if state.active
                    )
                });
        if tnt_active {
            return Ok(());
        }
    }
    if ctx.things.templates[them.template].crusher_level == 0
        || crate::contain::relationship(list, ctx, other, object)
            == crate::player::Relationship::Allies
    {
        return Ok(());
    }
    let Some(physics) = crate::physics::physics(list, ctx, other) else {
        return Ok(());
    };
    let me = &list.objects[object];
    let mut geom = me.geometry;
    geom.major_radius = 1.0;
    geom.minor_radius = 1.0;
    let crusher = CollideInfo {
        position: them.position,
        geom: them.geometry,
        angle: them.orientation,
    };
    let victim = CollideInfo {
        position: me.position,
        geom,
        angle: me.orientation,
    };
    if !geom_collides_with_geom(&crusher, &victim) {
        return Ok(());
    }
    let to = [
        me.position[0] - them.position[0],
        me.position[1] - them.position[1],
    ];
    if to[0] * physics.vel[0] + to[1] * physics.vel[1] > 0.0 {
        let name = |names: &[&str], wanted: &str| {
            names
                .iter()
                .position(|&n| n == wanted)
                .expect("a known name")
        };
        let info = crate::body::DamageInfo {
            damage_type: name(&oxide_hour_data::armor::DAMAGE_TYPE_NAMES, "CRUSH"),
            death_type: name(&oxide_hour_data::armor::DEATH_NAMES, "CRUSHED"),
            kill: false,
            source: Some(other),
            amount: HUGE_DAMAGE_AMOUNT,
            status_type: 0,
        };
        crate::body::attempt_damage(list, ctx, object, &info)?;
        // `friend_setUndetectedDefector( FALSE )`: my secret is out.
        crate::capture::clear_undetected_defector(list, object);
    }
    Ok(())
}

/// `CrateCollide::onCollide` once `executeCrateBehavior` used the crate
/// up: its `ExecuteFX` (`doFXObj` on the picker, as only the picker's
/// player may see it), then the crate is destroyed.
fn crate_used_up(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
    data: usize,
) -> io::Result<()> {
    let fx = crate_data(&ctx.things.module_data[data].data).and_then(|d| d.execute_fx);
    crate::fx_events::record_fx_obj(
        list,
        ctx,
        fx,
        crate::fx_events::FxCause::CrateExecute,
        other,
        0,
    );
    crate::destroy::destroy_object(list, ctx, object)
}

/// A crate's pickup sound, a `MiscAudio` field's, on the picker
/// (`setObjectID`).
fn crate_sound(list: &mut ObjectList, other: usize, field: &'static str) {
    let object = list.objects[other].id;
    list.fx_events.push(crate::fx_events::FxEvent::MiscSound {
        field,
        object,
        only_for: None,
    });
}

/// `CrateCollide::doSabotageFeedbackFX` (none for a fake building): the
/// victim type's `MiscAudio` sound at the victim's position, then its
/// drawable's `flashAsSelected`.
fn sabotage_feedback(list: &mut ObjectList, other: usize, field: &'static str) {
    let position = list.objects[other].position;
    list.fx_events.push(crate::fx_events::FxEvent::MiscSoundAt {
        field,
        position: Some(position),
        player: None,
    });
    list.fx_events.push(crate::fx_events::FxEvent::Flash {
        object: list.objects[other].id,
        colour: crate::fx_events::FlashColour::Selection,
    });
}

/// The crate collide part of a crate module's data.
fn crate_data(data: &ModuleData) -> Option<&CrateCollideModuleData> {
    Some(match data {
        ModuleData::CrateCollide(d) => d,
        ModuleData::ConvertToCarBombCrateCollide(d) => &d.crate_collide,
        ModuleData::VeterancyCrateCollide(d) => &d.crate_collide,
        ModuleData::MoneyCrateCollide(d) => &d.crate_collide,
        ModuleData::SabotageInternetCenterCrateCollide(d) => &d.crate_collide,
        ModuleData::SabotageMilitaryFactoryCrateCollide(d) => &d.crate_collide,
        ModuleData::SabotagePowerPlantCrateCollide(d) => &d.crate_collide,
        ModuleData::SabotageSupplyCenterCrateCollide(d) => &d.crate_collide,
        ModuleData::SabotageSupplyDropzoneCrateCollide(d) => &d.crate_collide,
        ModuleData::SalvageCrateCollide(d) => &d.crate_collide,
        ModuleData::UnitCrateCollide(d) => &d.crate_collide,
        _ => return None,
    })
}

/// `CrateCollide::isValidToExecute`: who may pick the crate up. The derived
/// crates' further checks are in [`module_would_like_to_collide_with`].
fn crate_is_valid_to_execute(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
    d: &CrateCollideModuleData,
) -> bool {
    let them = &list.objects[other];
    let template = &ctx.things.templates[them.template];
    let player = controlling_player(list, ctx, other);
    if player == 0 {
        return false;
    }
    let building = d.is_building_pickup && kind_of!(template, "STRUCTURE");
    let has_ai = them
        .modules
        .iter()
        .any(|m| matches!(m.state, ModuleState::Ai(_)));
    if !has_ai && !building {
        return false;
    }
    if template.kind_of & d.kind_of != d.kind_of || template.kind_of & d.kind_of_not != 0 {
        return false;
    }
    if them.effectively_dead {
        return false;
    }
    let me = &list.objects[object];
    // `CrateCollide::isValidToExecute` uses `isAboveTerrain`, which
    // resolves the object's layer. Fall back to the ground only for the
    // degenerate vertical bridge plane that the port refuses.
    let above = crate::ai::height_above_terrain(list, ctx, object).unwrap_or_else(|_| {
        me.position[2] - ground_height(ctx.terrain, me.position[0], me.position[1])
    }) > 0.0;
    if above && !building {
        return false;
    }
    if d.is_forbid_owner_player && controlling_player(list, ctx, object) == player {
        return false;
    }
    let p = &ctx.players.players[player];
    if d.is_human_only_pickup && p.player_type != PlayerType::Human {
        return false;
    }
    if d.pickup_science != SCIENCE_INVALID && !p.has_science(d.pickup_science) {
        return false;
    }
    !kind_of!(template, "PARACHUTE")
}

/// `WEAPONSET_CARBOMB`, indexed by `WEAPON_SET_NAMES`.
fn car_bomb_weapon_set() -> u32 {
    1 << WEAPON_SET_NAMES
        .iter()
        .position(|&n| n == "CARBOMB")
        .expect("a weapon set")
}

/// `CollideModuleInterface::wouldLikeToCollideWith`, which only a crate's module
/// answers, by its `isValidToExecute`: what `canEnterObject` asks of a unit that
/// would convert, hijack, sabotage, salvage or promote what it is going for.
pub(crate) fn would_like_to_collide_with(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> bool {
    let me = &list.objects[object];
    let nuggets = &ctx.things.templates[me.template].behavior_modules;
    me.modules.iter().any(|m| {
        let ModuleKind::Behavior(i) = m.kind else {
            return false;
        };
        let data = &ctx.things.module_data[nuggets[i].data].data;
        module_would_like_to_collide_with(list, ctx, object, other, &nuggets[i].name, data)
    })
}

/// One crate module's `isValidToExecute`.
fn module_would_like_to_collide_with(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
    name: &[u8],
    data: &ModuleData,
) -> bool {
    let me = &list.objects[object];
    let them = &list.objects[other];
    let template = &ctx.things.templates[them.template];
    let kind = |name: &str| is_kind_of(template, name);
    let enemies = || relationship(list, ctx, object, other) == Relationship::Enemies;
    let status = |name: &str| them.status & status_bit(name) != 0;
    let Some(d) = crate_data(data) else {
        return false;
    };
    if !crate_is_valid_to_execute(list, ctx, object, other, d) || them.effectively_dead {
        return false;
    }
    match name {
        b"ConvertToCarBombCrateCollide" => {
            let car_bomb = car_bomb_weapon_set();
            !kind("AIRCRAFT")
                && !kind("BOAT")
                && !status("IS_CARBOMB")
                && find_weapon_template_set(template, car_bomb).is_some_and(|set| {
                    template.weapon_sets[set].conditions & u128::from(car_bomb) != 0
                })
                && them.weapon_set_flags & car_bomb == 0
        }
        b"ConvertToHijackedVehicleCrateCollide" => {
            !kind("IMMUNE_TO_CAPTURE")
                && !kind("AIRCRAFT")
                && !kind("BOAT")
                && !kind("DRONE")
                && !status("HIJACKED")
                && enemies()
                && (!kind("TRANSPORT") || crate::contain::contain_count(list, ctx, other) == 0)
        }
        b"SabotageCommandCenterCrateCollide" => kind("COMMANDCENTER") && enemies(),
        b"SabotageFakeBuildingCrateCollide" => kind("FS_FAKE") && enemies(),
        b"SabotageInternetCenterCrateCollide" => kind("FS_INTERNET_CENTER") && enemies(),
        b"SabotageMilitaryFactoryCrateCollide" => {
            !kind("AIRCRAFT_CARRIER")
                && (kind("FS_BARRACKS") || kind("FS_WARFACTORY") || kind("FS_AIRFIELD"))
                && enemies()
        }
        b"SabotagePowerPlantCrateCollide" => kind("FS_POWER") && enemies(),
        b"SabotageSuperweaponCrateCollide" => {
            (kind("FS_SUPERWEAPON") || kind("FS_STRATEGY_CENTER")) && enemies()
        }
        b"SabotageSupplyCenterCrateCollide" => kind("FS_SUPPLY_CENTER") && enemies(),
        b"SabotageSupplyDropzoneCrateCollide" => kind("FS_SUPPLY_DROPZONE") && enemies(),
        b"SalvageCrateCollide" => kind("SALVAGER"),
        b"VeterancyCrateCollide" => {
            let ModuleData::VeterancyCrateCollide(v) = data else {
                return false;
            };
            let levels = veterancy_levels_to_gain(me, v);
            // ExperienceTracker::canGainExpForLevel: some of them, at least.
            levels > 0
                && them.veterancy_level < LEVEL_LAST
                && template.is_trainable
                && !crate::ai::chase::is_significantly_above_terrain(list, ctx, other)
                && (!v.is_pilot
                    || (controlling_player(list, ctx, other)
                        == controlling_player(list, ctx, object)
                        && !crate::ai::mood::is_using_airborne_locomotor(list, ctx, other)))
        }
        _ => true,
    }
}

/// `VeterancyCrateCollide::getLevelsToGain`.
fn veterancy_levels_to_gain(
    me: &crate::object::Object,
    d: &oxide_hour_data::module::VeterancyCrateCollideModuleData,
) -> usize {
    if d.adds_owner_veterancy {
        me.veterancy_level
    } else {
        1
    }
}

/// `VeterancyCrateCollide::executeCrateBehavior`: only if it is really going for
/// what it touched. That, or all of its player's near it, gain levels, a pilot's
/// unscaled; and a pilot's name goes to the vehicle. Whether the crate is used up.
fn execute_veterancy_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
    d: &oxide_hour_data::module::VeterancyCrateCollideModuleData,
) -> io::Result<bool> {
    let goal = crate::pathfind::ai_module(list, object).and_then(|m| {
        match &list.objects[object].modules[m].state {
            ModuleState::Ai(ai) => ai.machine.as_ref().map(|m| match &m.state {
                crate::module::AiStateId::Enter(enter) => enter.goal,
                _ => m.goal_object,
            }),
            _ => None,
        }
    });
    if goal != Some(list.objects[other].id) {
        return Ok(false);
    }
    let levels = veterancy_levels_to_gain(&list.objects[object], d);
    let range = d.range_of_effect as f32;
    if range == 0.0 {
        crate::object::gain_exp_for_level(list, other, levels, !d.is_pilot, ctx)?;
    } else {
        let player = controlling_player(list, ctx, other);
        let off_map = list.objects[other].off_map;
        let near = crate::partition::objects_in_range(
            list,
            other,
            range,
            crate::partition::DistanceCalc::Center2d,
            |o| Ok(controlling_player(list, ctx, o) == player && list.objects[o].off_map == off_map),
        )?;
        for near in near {
            crate::object::gain_exp_for_level(list, near, levels, !d.is_pilot, ctx)?;
        }
    }
    if d.is_pilot {
        let name = list.objects[object].name.clone();
        crate::script_engine::transfer_object_name(list, &name, other);
    }
    Ok(true)
}

/// The goal object `AIUpdateInterface::getGoalObject` reports: the enter
/// state keeps its own, and the attack states and the machine their own.
fn crate_goal_object(list: &ObjectList, object: usize, module: usize) -> crate::object::ObjectId {
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        return crate::object::INVALID_ID;
    };
    match ai.machine.as_ref().map(|machine| &machine.state) {
        Some(crate::module::AiStateId::Enter(enter)) => enter.goal,
        _ => crate::ai::attack::goal_object(list, object, module),
    }
}

/// The team a null `Player::getDefaultTeam` stands in for: the neutral
/// player's default team, as `Object`'s constructor uses for a null creation
/// team. A game with neither is invalid data.
fn null_team_stand_in(ctx: &NewObjectContext<'_>, player: usize) -> io::Result<usize> {
    ctx.players.players[player]
        .default_team
        .or(ctx.players.players[0].default_team)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a player without a default team needs the neutral player's default team",
            )
        })
}

/// `ConvertToCarBombCrateCollide::executeCrateBehavior`: only its AI's goal
/// object (any valid target without an AI). A booby trap on the target goes
/// off first and cancels the conversion if either then dies. The target takes
/// the car bomb weapon set flag, defects to the terrorist's default team with
/// no detection time (the neutral player's default team when it has none),
/// gets the terrorist's script name, vision and shroud range (which relooks
/// when it changes), takes the `IS_CARBOMB` status bit, and takes the
/// terrorist's veterancy level. The crate is used up unless it returns false.
/// The FX and the radar's remove and add are the client's.
fn execute_car_bomb_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    if let Some(module) = crate::pathfind::ai_module(list, object) {
        if crate_goal_object(list, object, module) != list.objects[other].id {
            return Ok(false);
        }
    }
    if crate::sticky_bomb::check_and_detonate(list, ctx, other, Some(object))?
        && (list.objects[other].effectively_dead || list.objects[object].effectively_dead)
    {
        return Ok(false);
    }
    // `Object::setWeaponSetFlag` updates the weapon set at once.
    crate::object::set_weapon_set_flag(list, ctx, other, car_bomb_weapon_set());
    // `Player::getDefaultTeam` returns null in the original. A null team has
    // no representation here, so it stands in as the neutral player's default
    // team, as `Object`'s constructor does for a null creation team.
    let player = controlling_player(list, ctx, object);
    let team = null_team_stand_in(ctx, player)?;
    crate::capture::defect(list, ctx, other, team)?;
    let name = list.objects[object].name.clone();
    crate::script_engine::transfer_object_name(list, &name, other);
    let vision = list.objects[object].vision_range;
    let shroud = list.objects[object].shroud_clearing_range;
    list.objects[other].vision_range = vision;
    // `Object::setShroudClearingRange`: a changed range relooks, unless the
    // object is still at the origin.
    if shroud != list.objects[other].shroud_clearing_range {
        list.objects[other].shroud_clearing_range = shroud;
        if list.objects[other].position != [0.0; 3] {
            crate::partition::handle_partition_cell_maintenance(list, ctx, other);
        }
    }
    list.objects[other].status |= status_bit!("IS_CARBOMB");
    let level = list.objects[object].veterancy_level;
    crate::object::set_veterancy_level(list, other, level, ctx)?;
    Ok(true)
}

/// `ConvertToHijackedVehicleCrateCollide::executeCrateBehavior`: only its AI's
/// goal object (any valid target without an AI). The target changes to the
/// hijacker's default team (the neutral player's default team when it has
/// none), takes the `HIJACKED` status bit, has its AI move to its own position
/// and then idle, and has every pending dozer task cancelled. The hijacker's
/// script name goes to the target and the greater of their two veterancy levels
/// is put on both. With no `EjectPilotDie` on the target the hijacker is
/// destroyed and the crate used up; with one, the hijacker's `HijackerUpdate`
/// rides in the target, hidden and out of the partition manager, until the
/// target is gone.
fn execute_hijack_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    if let Some(module) = crate::pathfind::ai_module(list, object) {
        if crate_goal_object(list, object, module) != list.objects[other].id {
            return Ok(false);
        }
    }
    // `TheRadar->tryInfiltrationEvent` and the `EVA_VehicleStolen` event are
    // the client's.
    // `Player::getDefaultTeam` returns null in the original, and `setTeam`
    // could take that null team. A null team has no representation here, so it
    // stands in as the neutral player's default team, as `Object`'s
    // constructor does for a null creation team.
    let player = controlling_player(list, ctx, object);
    let team = null_team_stand_in(ctx, player)?;
    crate::capture::set_team(list, ctx, other, team)?;
    list.objects[other].status |= status_bit!("HIJACKED");

    // The original assumes `AIUpdateInterface` is valid because
    // `CrateCollide::isValidToExecute` checks it, except for a building
    // pickup. Without one there is no AI to move, idle or take the target's
    // dozer tasks, so those calls are skipped and the rest of the hijack runs.
    if let Some(target_ai) = crate::pathfind::ai_module(list, other) {
        let position = list.objects[other].position;
        crate::ai::moving::ai_move_to_position(
            list,
            ctx,
            other,
            target_ai,
            position,
            CommandSource::Ai,
        )?;
        crate::ai_player::ai_idle_from(list, ctx, other, CommandSource::Ai)?;
        let has_dozer = match &list.objects[other].modules[target_ai].state {
            ModuleState::Ai(ai) => ai.dozer.is_some(),
            _ => false,
        };
        if has_dozer {
            crate::ai::dozer::cancel_every_task(list, ctx, other)?;
        }
    }
    // `AudioEventRTS hijackEvent( "HijackDriver", obj->getID() )`.
    list.fx_events.push(crate::fx_events::FxEvent::Sound {
        event: b"HijackDriver".to_vec(),
        object: Some(list.objects[object].id),
        position: None,
        player: None,
    });
    let name = list.objects[object].name.clone();
    crate::script_engine::transfer_object_name(list, &name, other);
    let level = list.objects[object]
        .veterancy_level
        .max(list.objects[other].veterancy_level);
    // `setVeterancyLevel(highestLevel, FALSE)`: no promotion feedback.
    crate::object::set_veterancy_level_quietly(list, object, level, ctx)?;
    crate::object::set_veterancy_level_quietly(list, other, level, ctx)?;

    let target_can_eject = ctx.things.templates[list.objects[other].template]
        .behavior_modules
        .iter()
        .any(|module| {
            matches!(
                ctx.things.module_data[module.data].data,
                ModuleData::EjectPilotDie(_)
            )
        });
    if !target_can_eject {
        crate::destroy::destroy_object(list, ctx, object)?;
        return Ok(true);
    }

    // `findUpdateModule(NAMEKEY("HijackerUpdate"))`: only the first one is
    // touched. A hijacker without one still leaves the world below; the
    // original does not check for it.
    if let Some(module) = hijacker_update_module(list, ctx, object) {
        let target = list.objects[other].id;
        let ride = hijacker_ride_mut(list, object, module);
        ride.target = target;
        ride.is_in_vehicle = true;
        ride.update = true;
        // `m_ejectPos` is not written here: the original leaves the last
        // ride's position until the next update overwrites it.
        list.objects[object].status |=
            OBJECT_STATUS_NO_COLLISIONS | status_bit!("MASKED") | status_bit!("UNSELECTABLE");
    }
    // `obj->leaveGroup()`.
    list.leave_ai_group(object);
    if crate::pathfind::ai_module(list, object).is_some() {
        // By idling, the hijacker does not re-enter the target after this.
        crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
    }
    // The new ride takes the hijacker's vision and shroud clearing range.
    let vision = list.objects[object].vision_range;
    let shroud = list.objects[object].shroud_clearing_range;
    list.objects[other].vision_range = vision;
    crate::shroud_range::set_shroud_clearing_range(list, ctx, other, shroud);
    // The hijacker rides hidden: out of the partition manager, its drawable
    // hidden in the original (the client's). The crate is not used up.
    crate::partition::unregister_object(list, object);
    Ok(false)
}

/// The first `HijackerUpdate` behavior module, as `findUpdateModule` finds it.
fn hijacker_update_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    let nuggets = &ctx.things.templates[list.objects[object].template].behavior_modules;
    list.objects[object]
        .modules
        .iter()
        .position(|module| match module.kind {
            ModuleKind::Behavior(i) => nuggets[i].name == b"HijackerUpdate",
            ModuleKind::Helper(_) => false,
        })
}

fn hijacker_ride_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut HijackerRide {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Hijacker(ride) => ride,
        _ => unreachable!("a HijackerUpdate"),
    }
}

/// `HijackerUpdate::update`: while flagged, a hijacker in a vehicle follows
/// the target's position, keeps the greater of their veterancy levels on both,
/// and records whether the target is significantly above the terrain and where
/// it last was. Once the target is gone it rejoins the partition manager,
/// takes back its collisions, mask and selectability, idles, and drops into
/// the `ParachuteName` container at the recorded position if the target was
/// airborne. The drawable's visibility is the client's. Every frame.
pub(crate) fn update_hijacker(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &HijackerUpdateModuleData,
) -> io::Result<u32> {
    let ride = hijacker_ride_mut(list, object, module);
    let (update, in_vehicle, target, eject_pos, was_airborne) = (
        ride.update,
        ride.is_in_vehicle,
        ride.target,
        ride.eject_pos,
        ride.was_target_airborne,
    );
    if !update {
        return Ok(crate::update::UPDATE_SLEEP_NONE);
    }
    if !in_vehicle {
        hijacker_ride_mut(list, object, module).was_target_airborne = false;
        return Ok(crate::update::UPDATE_SLEEP_NONE);
    }
    let Some(target) = list.find(target) else {
        return eject_hijacker(list, ctx, object, module, was_airborne, eject_pos, data);
    };
    // The target is alive: follow it, sample the ejection facts, then give
    // both the greater veterancy level.
    let position = list.objects[target].position;
    crate::object::set_position(list, ctx, object, position)?;
    let airborne = crate::ai::chase::is_significantly_above_terrain(list, ctx, target);
    {
        let ride = hijacker_ride_mut(list, object, module);
        ride.was_target_airborne = airborne;
        ride.eject_pos = position;
    }
    let level = list.objects[object]
        .veterancy_level
        .max(list.objects[target].veterancy_level);
    crate::object::set_veterancy_level(list, object, level, ctx)?;
    crate::object::set_veterancy_level(list, target, level, ctx)?;
    Ok(crate::update::UPDATE_SLEEP_NONE)
}

/// The target is gone: `HijackerUpdate::update`'s ejection branch.
fn eject_hijacker(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    was_target_airborne: bool,
    eject_pos: [f32; 3],
    data: &HijackerUpdateModuleData,
) -> io::Result<u32> {
    crate::partition::register_object(list, object);
    // `getDrawable()->setDrawableHidden(false)` is the client's.
    let clear = OBJECT_STATUS_NO_COLLISIONS | status_bit!("MASKED") | status_bit!("UNSELECTABLE");
    list.objects[object].status &= !clear;
    if crate::pathfind::ai_module(list, object).is_some() {
        crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
    }
    if was_target_airborne {
        if let Some(template) = ctx.things.find_index(&data.parachute_name) {
            let team = list.objects[object].team;
            let container = crate::object::new_object(list, ctx, template, Some(team), 0)?;
            crate::object::set_position(list, ctx, container, eject_pos)?;
            if let Some((module, d)) = crate::parachute::parachute_module(list, ctx, container) {
                if crate::parachute::is_valid_container_for(list, ctx, container, module, object, d)
                {
                    crate::parachute::add_to_contain(list, ctx, container, module, object)?;
                }
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "a hijacker's ParachuteName container other than a ParachuteContain is not ported",
                ));
            }
        }
    }
    {
        let ride = hijacker_ride_mut(list, object, module);
        ride.target = crate::object::INVALID_ID;
        ride.is_in_vehicle = false;
        ride.update = false;
        ride.was_target_airborne = false;
    }
    Ok(crate::update::UPDATE_SLEEP_NONE)
}

/// A `WeaponSetFlags` or `ArmorSetFlags` bit by name.
fn set_flag_bit(names: &[&str], name: &str) -> u32 {
    1 << names
        .iter()
        .position(|&n| n == name)
        .expect("a known set flag")
}

/// `Object::testArmorSetFlag`, without an active body having no flags.
fn armor_set_flags(list: &ObjectList, object: usize) -> u32 {
    let Some(module) = list.objects[object].body else {
        return 0;
    };
    match &list.objects[object].modules[module].state {
        ModuleState::ActiveBody(body) => body.armor_set_flags,
        _ => 0,
    }
}

/// `Object::setArmorSetFlag`, `clearArmorSetFlag` and `testArmorSetFlag`.
fn armor_set_flags_mut(list: &mut ObjectList, object: usize) -> Option<&mut u32> {
    let module = list.objects[object].body?;
    match &mut list.objects[object].modules[module].state {
        ModuleState::ActiveBody(body) => Some(&mut body.armor_set_flags),
        _ => None,
    }
}

/// `SalvageCrateCollide::eligibleForArmorSet`.
fn salvage_eligible_for_armor_set(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    other: usize,
) -> bool {
    let template = &ctx.things.templates[list.objects[other].template];
    let two = set_flag_bit(&ARMOR_SET_NAMES, "CRATE_UPGRADE_TWO");
    kind_of!(template, "ARMOR_SALVAGER") && armor_set_flags(list, other) & two == 0
}

/// `SalvageCrateCollide::eligibleForWeaponSet`.
fn salvage_eligible_for_weapon_set(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    other: usize,
) -> bool {
    let template = &ctx.things.templates[list.objects[other].template];
    let two = set_flag_bit(&WEAPON_SET_NAMES, "CRATEUPGRADE_TWO");
    kind_of!(template, "WEAPON_SALVAGER") && list.objects[other].weapon_set_flags & two == 0
}

/// `SalvageCrateCollide::eligibleForLevel`: not heroic and trainable.
fn salvage_eligible_for_level(list: &ObjectList, ctx: &NewObjectContext<'_>, other: usize) -> bool {
    list.objects[other].veterancy_level != LEVEL_LAST
        && ctx.things.templates[list.objects[other].template].is_trainable
}

/// `SalvageCrateCollide::testWeaponChance`: a certain chance draws nothing.
fn salvage_test_weapon_chance(
    ctx: &mut NewObjectContext<'_>,
    d: &oxide_hour_data::module::SalvageCrateCollideModuleData,
) -> bool {
    d.weapon_chance == 1.0 || ctx.random.real_f32(0.0, 1.0) < d.weapon_chance
}

/// `SalvageCrateCollide::testLevelChance`: a certain chance draws nothing.
fn salvage_test_level_chance(
    ctx: &mut NewObjectContext<'_>,
    d: &oxide_hour_data::module::SalvageCrateCollideModuleData,
) -> bool {
    d.level_chance == 1.0 || ctx.random.real_f32(0.0, 1.0) < d.level_chance
}

/// `SalvageCrateCollide::doArmorSet`: the first upgrade, then the second,
/// with the art's `ARMORSET_CRATEUPGRADE_ONE` and `_TWO` to match.
fn salvage_do_armor_set(list: &mut ObjectList, other: usize) {
    let one = set_flag_bit(&ARMOR_SET_NAMES, "CRATE_UPGRADE_ONE");
    let two = set_flag_bit(&ARMOR_SET_NAMES, "CRATE_UPGRADE_TWO");
    let had_one = armor_set_flags(list, other) & one != 0;
    if let Some(flags) = armor_set_flags_mut(list, other) {
        if had_one {
            *flags &= !one;
            *flags |= two;
        } else {
            *flags |= one;
        }
    }
    let art_one = crate::art::condition_bit("ARMORSET_CRATEUPGRADE_ONE");
    let conditions = &mut list.objects[other].module_conditions;
    if had_one {
        *conditions =
            (*conditions & !art_one) | crate::art::condition_bit("ARMORSET_CRATEUPGRADE_TWO");
    } else {
        *conditions |= art_one;
    }
}

/// `SalvageCrateCollide::doWeaponSet`: the first upgrade, then the second,
/// each flag change through `Object::setWeaponSetFlag` or
/// `clearWeaponSetFlag`, which reload the weapon set at once.
fn salvage_do_weapon_set(list: &mut ObjectList, ctx: &NewObjectContext<'_>, other: usize) {
    let one = set_flag_bit(&WEAPON_SET_NAMES, "CRATEUPGRADE_ONE");
    let two = set_flag_bit(&WEAPON_SET_NAMES, "CRATEUPGRADE_TWO");
    if list.objects[other].weapon_set_flags & one != 0 {
        crate::object::clear_weapon_set_flag(list, ctx, other, one);
        crate::object::set_weapon_set_flag(list, ctx, other, two);
    } else {
        crate::object::set_weapon_set_flag(list, ctx, other, one);
    }
}

/// `SalvageCrateCollide::doMoney`: the range's draw, but none for a
/// constant one, then a positive amount to the picker's player.
fn salvage_do_money(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    other: usize,
    d: &oxide_hour_data::module::SalvageCrateCollideModuleData,
) {
    let money = if d.minimum_money != d.maximum_money {
        ctx.random.inclusive_i32(d.minimum_money, d.maximum_money)
    } else {
        d.minimum_money
    };
    if money > 0 {
        let player = controlling_player(list, ctx, other);
        let p = &mut ctx.players.players[player];
        p.money = p.money.wrapping_add(money as u32);
        p.money_earned = p.money_earned.wrapping_add(money);
    }
}

/// `SalvageCrateCollide::executeCrateBehavior`: the first eligible armor
/// upgrade, else a weapon upgrade when its chance passes, else a level when
/// its chance passes, else money. It always uses the crate up.
fn execute_salvage_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    other: usize,
    d: &oxide_hour_data::module::SalvageCrateCollideModuleData,
) -> io::Result<bool> {
    // Each branch's pickup sound on the picker; a level gain's is its
    // promotion's.
    if salvage_eligible_for_armor_set(list, ctx, other) {
        salvage_do_armor_set(list, other);
        crate_sound(list, other, "CrateSalvage");
    } else if salvage_eligible_for_weapon_set(list, ctx, other)
        && salvage_test_weapon_chance(ctx, d)
    {
        salvage_do_weapon_set(list, ctx, other);
        crate_sound(list, other, "CrateSalvage");
    } else if salvage_eligible_for_level(list, ctx, other) && salvage_test_level_chance(ctx, d) {
        crate::object::gain_exp_for_level(list, other, 1, true, ctx)?;
    } else {
        salvage_do_money(list, ctx, other, d);
        crate_sound(list, other, "CrateMoney");
    }
    // `recordSalvageCollected()`.
    let player = crate::upgrade::controlling_player(list, ctx, other);
    if let Some(stats) = crate::academy::stats(ctx, player) {
        stats.salvage_collected += 1;
    }
    Ok(true)
}

/// `UnitCrateCollide::executeCrateBehavior`: `UnitCount` units of the
/// named template on the picker's player's default team, the neutral
/// player's default team when it has none, each near the picker and at its
/// orientation. A template that does not exist leaves the crate alone.
fn execute_unit_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    other: usize,
    d: &oxide_hour_data::module::UnitCrateCollideModuleData,
) -> io::Result<bool> {
    let Some(template) = ctx.things.find_index(&d.unit_type) else {
        return Ok(false);
    };
    let player = controlling_player(list, ctx, other);
    for _ in 0..d.unit_count {
        // `ThingFactory::newObject` takes this team as it is; a player
        // without a default team passes none, and the object constructor
        // puts the unit on the neutral player's default team, as the
        // original's null team does.
        let team = ctx.players.players[player].default_team;
        let made = crate::object::new_object(list, ctx, template, team, 0)?;
        let center = list.objects[other].position;
        let spot = crate::build_assistant::find_position_around(
            list,
            ctx,
            center,
            20.0,
            crate::build_assistant::ANY_Z_DELTA,
            None,
        )?
        .unwrap_or(center);
        let orientation = list.objects[other].orientation;
        set_orientation(list, ctx, made, orientation)?;
        set_position(list, ctx, made, spot)?;
    }
    crate_sound(list, other, "CrateFreeUnit");
    Ok(true)
}

/// `SabotageCommandCenterCrateCollide::executeCrateBehavior` and
/// `SabotageSuperweaponCrateCollide::executeCrateBehavior`: only the AI's
/// goal object, then every special power of the target recharges. Whether
/// the crate is used up.
fn execute_sabotage_recharge_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    if let Some(module) = crate::pathfind::ai_module(list, object) {
        if crate_goal_object(list, object, module) != list.objects[other].id {
            return Ok(false);
        }
    }
    sabotage_feedback(list, other, "SabotageResetTimeBuilding");
    let player = controlling_player(list, ctx, other);
    let now = ctx.frame;
    for module in 0..list.objects[other].modules.len() {
        let power = match &list.objects[other].modules[module].state {
            ModuleState::SpecialPower(timer) => timer.power.clone(),
            _ => continue,
        };
        let Some(template) = ctx.special_powers.find(&power) else {
            continue;
        };
        let (shared, name, reload) = (
            template.shared_synced_timer,
            template.name.clone(),
            template.reload_time,
        );
        if shared {
            ctx.players.players[player]
                .reset_or_start_special_power_ready_frame(&name, reload, now);
        } else if let ModuleState::SpecialPower(timer) =
            &mut list.objects[other].modules[module].state
        {
            timer.available_on_frame = now.wrapping_add(reload);
        }
    }
    Ok(true)
}

/// `SabotageSupplyCenterCrateCollide::executeCrateBehavior`: only the AI's
/// goal object, then `min(StealCashAmount, target money)` moves from the
/// target's player to the saboteur's and counts as earned. Whether the
/// crate is used up.
fn execute_sabotage_supply_center_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
    d: &oxide_hour_data::module::SabotageSupplyCenterCrateCollideModuleData,
) -> io::Result<bool> {
    if let Some(module) = crate::pathfind::ai_module(list, object) {
        if crate_goal_object(list, object, module) != list.objects[other].id {
            return Ok(false);
        }
    }
    sabotage_feedback(list, other, "MoneyWithdrawSound");
    let source_player = controlling_player(list, ctx, object);
    let target_player = controlling_player(list, ctx, other);
    let cash = ctx.players.players[target_player]
        .money
        .min(d.steal_cash_amount);
    if cash > 0 {
        ctx.players.players[target_player].money -= cash;
        let player = &mut ctx.players.players[source_player];
        player.money = player.money.wrapping_add(cash);
        player.money_earned = player.money_earned.wrapping_add(cash as i32);
    }
    Ok(true)
}

/// `SabotagePowerPlantCrateCollide::executeCrateBehavior`: only the AI's
/// goal object, then the target's player records the power outage until the
/// configured frame and goes brown out immediately. Whether the crate is
/// used up.
fn execute_sabotage_power_plant_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
    d: &oxide_hour_data::module::SabotagePowerPlantCrateCollideModuleData,
) -> io::Result<bool> {
    if let Some(module) = crate::pathfind::ai_module(list, object) {
        if crate_goal_object(list, object, module) != list.objects[other].id {
            return Ok(false);
        }
    }
    sabotage_feedback(list, other, "SabotageShutDownBuilding");
    let player = controlling_player(list, ctx, other);
    let frame = ctx.frame.wrapping_add(d.power_sabotage_frames);
    ctx.players.players[player].set_power_sabotaged_till_frame(frame);
    crate::player::Player::on_power_brown_out_change(list, ctx, player, true);
    Ok(true)
}

/// `SabotageInternetCenterCrateCollide::executeCrateBehavior`: only the AI's
/// goal object, then every `SpyVisionUpdate` of every internet center of the
/// target's player is disabled until the configured frame, the target is
/// `DISABLED_HACKED` the same way, and every hacker inside it is too.
/// Whether the crate is used up.
fn execute_sabotage_internet_center_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
    d: &oxide_hour_data::module::SabotageInternetCenterCrateCollideModuleData,
) -> io::Result<bool> {
    if let Some(module) = crate::pathfind::ai_module(list, object) {
        if crate_goal_object(list, object, module) != list.objects[other].id {
            return Ok(false);
        }
    }
    sabotage_feedback(list, other, "SabotageShutDownBuilding");
    let frame = ctx.frame.wrapping_add(d.sabotage_frames);
    // `disableInternetCenterSpyVision` walks every internet center of the
    // target's player and calls `SpyVisionUpdate::setDisabledUntilFrame` on
    // each of its updates, before the target itself is disabled.
    let target_player = controlling_player(list, ctx, other);
    let centers: Vec<usize> = list
        .slot_list()
        .into_iter()
        .rev()
        .filter(|&center| {
            kind_of!(
                &ctx.things.templates[list.objects[center].template],
                "FS_INTERNET_CENTER"
            ) && controlling_player(list, ctx, center) == target_player
        })
        .collect();
    for center in centers {
        let updates: Vec<(usize, oxide_hour_data::module::SpyVisionUpdateModuleData)> =
            (0..list.objects[center].modules.len())
                .filter_map(|module| {
                    match crate::upgrade::module_data(list, ctx, center, module)? {
                        ModuleData::SpyVisionUpdate(update) => Some((module, update.clone())),
                        _ => None,
                    }
                })
                .collect();
        for (module, update) in updates {
            crate::module::spy_vision::set_disabled_until_frame(
                list, ctx, center, module, &update, frame,
            );
        }
    }
    crate::properties::set_disabled_until(list, ctx, other, DISABLED_HACKED, frame)?;
    // `ContainModuleInterface::iterateContained(disableHacker, frame, FALSE)`:
    // direct riders only, in their contained order, whatever their kind.
    let riders = crate::ai::group::rider_list(list, ctx, other);
    for rider in riders {
        crate::properties::set_disabled_until(list, ctx, rider, DISABLED_HACKED, frame)?;
    }
    Ok(true)
}

/// `SabotageMilitaryFactoryCrateCollide::executeCrateBehavior`: only the AI's
/// goal object, then the factory is `DISABLED_HACKED` until the configured
/// frame. Whether the crate is used up.
fn execute_sabotage_military_factory_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
    d: &oxide_hour_data::module::SabotageMilitaryFactoryCrateCollideModuleData,
) -> io::Result<bool> {
    if let Some(module) = crate::pathfind::ai_module(list, object) {
        if crate_goal_object(list, object, module) != list.objects[other].id {
            return Ok(false);
        }
    }
    sabotage_feedback(list, other, "SabotageShutDownBuilding");
    let frame = ctx.frame.wrapping_add(d.sabotage_frames);
    crate::properties::set_disabled_until(list, ctx, other, DISABLED_HACKED, frame)?;
    Ok(true)
}

/// `SabotageSupplyDropzoneCrateCollide::executeCrateBehavior`: only the AI's
/// goal object, then the target's `OCLUpdate` timer starts a fresh random
/// delay, and `min(StealCashAmount, target money)` moves from the target's
/// player to the saboteur's and counts as earned. Whether the crate is used
/// up.
fn execute_sabotage_supply_dropzone_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
    d: &oxide_hour_data::module::SabotageSupplyDropzoneCrateCollideModuleData,
) -> io::Result<bool> {
    if let Some(module) = crate::pathfind::ai_module(list, object) {
        if crate_goal_object(list, object, module) != list.objects[other].id {
            return Ok(false);
        }
    }
    sabotage_feedback(list, other, "MoneyWithdrawSound");
    // `OCLUpdate::resetTimer` calls `setNextCreationFrame`: one logic random
    // draw from `MinDelay..=MaxDelay`, and the timer restarts now.
    let nuggets = &ctx.things.templates[list.objects[other].template].behavior_modules;
    let ocl = list.objects[other]
        .modules
        .iter()
        .enumerate()
        .find_map(|(module, state)| {
            let ModuleKind::Behavior(i) = state.kind else {
                return None;
            };
            match &ctx.things.module_data[nuggets[i].data].data {
                ModuleData::OCLUpdate(data) if matches!(state.state, ModuleState::Ocl(_)) => {
                    Some((module, data.min_delay, data.max_delay))
                }
                _ => None,
            }
        });
    if let Some((module, min_delay, max_delay)) = ocl {
        let delay = ctx.random.inclusive_i32(min_delay as i32, max_delay as i32) as u32;
        let ModuleState::Ocl(state) = &mut list.objects[other].modules[module].state else {
            unreachable!("an OCLUpdate module");
        };
        state.timer_started_frame = ctx.frame;
        state.next_creation_frame = ctx.frame.wrapping_add(delay);
    }
    let source_player = controlling_player(list, ctx, object);
    let target_player = controlling_player(list, ctx, other);
    let cash = ctx.players.players[target_player]
        .money
        .min(d.steal_cash_amount);
    if cash > 0 {
        ctx.players.players[target_player].money -= cash;
        let player = &mut ctx.players.players[source_player];
        player.money = player.money.wrapping_add(cash);
        player.money_earned = player.money_earned.wrapping_add(cash as i32);
    }
    Ok(true)
}

/// `SabotageFakeBuildingCrateCollide::executeCrateBehavior`, from EA's
/// `SabotageFakeBuilding.cpp`: only the AI's goal object, then the fake
/// building takes its own maximum health in unresistable, detonated damage
/// from the saboteur. Whether the crate is used up. The original's player
/// guard is implied by `isValidToExecute`, which refuses an object without
/// a controlling player.
fn execute_sabotage_fake_building_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    if let Some(module) = crate::pathfind::ai_module(list, object) {
        if crate_goal_object(list, object, module) != list.objects[other].id {
            return Ok(false);
        }
    }
    let name = |names: &[&str], wanted: &str| {
        names
            .iter()
            .position(|&n| n == wanted)
            .expect("a known name")
    };
    let info = crate::body::DamageInfo {
        damage_type: name(&oxide_hour_data::armor::DAMAGE_TYPE_NAMES, "UNRESISTABLE"),
        death_type: name(&oxide_hour_data::armor::DEATH_NAMES, "DETONATED"),
        source: Some(object),
        amount: crate::body::max_health(&list.objects[other]),
        kill: false,
        status_type: 0,
    };
    crate::body::attempt_damage(list, ctx, other, &info)?;
    Ok(true)
}

/// Whether a behavior module of this name has a collide interface: the
/// crate collides, every contain, physics (and railroads), toppling,
/// minefields, prisons and POW trucks, and the weapon and squish
/// collides.
fn is_collide_module(name: &[u8]) -> bool {
    name.ends_with(b"CrateCollide")
        || name.ends_with(b"Contain")
        || matches!(
            name,
            b"PhysicsBehavior"
                | b"RailroadBehavior"
                | b"ToppleUpdate"
                | b"MinefieldBehavior"
                | b"PrisonBehavior"
                | b"PropagandaCenterBehavior"
                | b"POWTruckBehavior"
                | b"FireWeaponCollide"
                | b"SquishCollide"
        )
}

/// `Weapon::loadAmmoNow` does not restart a full clip's reload delay, so
/// retail's one-round self-reloading weapon stays on that delay between
/// collisions. A weapon made for each shot would fire every time instead,
/// so the dispatch keeps this module's weapon across collisions for it.
fn self_reloading_single_shot(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    template: &oxide_hour_data::weapon::WeaponTemplate,
) -> io::Result<bool> {
    if template.clip_size != 1
        || oxide_hour_data::weapon::WEAPON_RELOAD_NAMES[template.reload_type] != "YES"
    {
        return Ok(false);
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let shared = o
        .weapon_set
        .set
        .is_some_and(|s| thing.weapon_sets[s].share_weapon_reload_time);
    if shared {
        return Ok(false);
    }
    let bonus = crate::weapon::compute_bonus(list, ctx, object, template)?;
    let reload = (template.clip_reload_time as f32 / bonus[crate::weapon::BONUS_RATE_OF_FIRE])
        .floor() as u32;
    Ok(reload > 0)
}

/// `Weapon::processRequestAssistance` and `makeAssistanceRequest`: the
/// objects of the shooter's player, its kind and within the weapon's range
/// across the ground, with an `AssistedTargetingUpdate` free to assist.
/// This mirrors the weapon module's helper, which a thrown-away collision
/// weapon cannot reach.
fn request_assistance(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    requesting: usize,
    victim: usize,
    template: &WeaponTemplate,
) -> io::Result<()> {
    let player = controlling_player(list, ctx, requesting);
    let range_sqr = template.request_assist_range * template.request_assist_range;
    let mut members = Vec::new();
    for &prototype in &ctx.players.players[player].team_prototypes {
        for team in ctx.teams.teams.iter().filter(|t| t.prototype == prototype) {
            members.extend(team.members.iter().copied());
        }
    }
    for request_of in members {
        if request_of == requesting
            || !crate::contain::is_equivalent_to(
                ctx,
                list.objects[request_of].template,
                list.objects[requesting].template,
            )
        {
            continue;
        }
        let (a, b) = (
            list.objects[request_of].position,
            list.objects[requesting].position,
        );
        let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
        if dx * dx + dy * dy > range_sqr {
            continue;
        }
        let assist = (0..list.objects[request_of].modules.len()).find_map(|m| {
            match crate::upgrade::module_data(list, ctx, request_of, m) {
                Some(ModuleData::AssistedTargetingUpdate(d)) => Some(d),
                _ => None,
            }
        });
        let Some(assist) = assist else {
            continue;
        };
        if is_free_to_assist(list, ctx, request_of)? {
            assist_attack(list, ctx, request_of, requesting, victim, assist)?;
        }
    }
    Ok(())
}

/// `AssistedTargetingUpdate::isFreeToAssist`: able to attack, its current
/// weapon ready.
fn is_free_to_assist(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<bool> {
    if !crate::ai::mood::is_able_to_attack(list, ctx, object)? {
        return Ok(false);
    }
    crate::ai::attack::update_weapon_set(list, ctx, object);
    let now = ctx.frame;
    let set = &mut list.objects[object].weapon_set;
    let current = set.current;
    Ok(set.weapons[current]
        .as_mut()
        .is_some_and(|w| w.get_status(now) == crate::weapon::WeaponStatus::ReadyToFire))
}

/// `AssistedTargetingUpdate::assistAttack`: the weapon is locked till it
/// empties or the attack is over, then the clip's worth of shots go at
/// the victim, with the two feedback lasers.
fn assist_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    requesting: usize,
    victim: usize,
    d: &oxide_hour_data::module::AssistedTargetingUpdateModuleData,
) -> io::Result<()> {
    let Some(ai) = crate::pathfind::ai_module(list, object) else {
        return Ok(());
    };
    crate::weapon::set_weapon_lock(
        &mut list.objects[object].weapon_set,
        d.weapon_slot,
        crate::weapon::WeaponLock::Temporarily,
    );
    crate::ai::attack::ai_attack_object_with_max_shots(
        list,
        ctx,
        object,
        ai,
        victim,
        d.clip_size,
        CommandSource::Ai,
    )?;
    make_feedback_laser(
        list,
        ctx,
        object,
        &d.laser_from_assisted_name,
        requesting,
        object,
    )?;
    make_feedback_laser(list, ctx, object, &d.laser_to_target_name, object, victim)
}

/// `AssistedTargetingUpdate::makeFeedbackLaser`: a laser of the player's
/// default team, destroyed if its drawable has no `LaserUpdate`, else put
/// at the laser's start. `initLaser` is the client's.
fn make_feedback_laser(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    name: &[u8],
    from: usize,
    to: usize,
) -> io::Result<()> {
    let Some(template) = ctx.things.find_index(name) else {
        return Ok(());
    };
    let player = controlling_player(list, ctx, object);
    let team = ctx.players.players[player].default_team;
    let laser = crate::object::new_object(list, ctx, template, team, 0)?;
    let has_laser_update = ctx.things.templates[template]
        .client_update_modules
        .iter()
        .any(|m| m.name == b"LaserUpdate");
    if !has_laser_update {
        return crate::destroy::destroy_object(list, ctx, laser);
    }
    let position = list.objects[from].position;
    crate::object::set_position(list, ctx, laser, position)?;
    // `initLaser(getObject(), to, from's position, to's position, "")`.
    let end = list.objects[to].position;
    crate::fx_events::record_laser(list, laser, object, position, end, b"");
    Ok(())
}

/// A self-reloading one-round collision weapon is loaded before each shot
/// (`Weapon::loadAmmoNow`) but does not restart a full clip's reload delay,
/// so retail's weapon fires only once its reload time has passed. The
/// module's persistent weapon lives in [`ModuleState::FireWeapon`] (the
/// same weapon state `FireWeaponUpdate` uses) and fires through the
/// existing thrown-away-weapon path, with the post-shot clip accounting
/// `Weapon::privateFireWeapon` would apply.
fn fire_persistent_collide_weapon(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    template: &WeaponTemplate,
    other: usize,
) -> io::Result<()> {
    let now = ctx.frame;
    let stored = matches!(
        &list.objects[object].modules[module].state,
        ModuleState::FireWeapon {
            weapon: Some(weapon),
            ..
        } if weapon.template == template.name_key
    );
    if !stored {
        list.objects[object].modules[module].state = ModuleState::FireWeapon {
            weapon: Some(crate::weapon::Weapon::loaded(template, now)),
            initial_delay_frame: 0,
        };
    }
    let ready = match &mut list.objects[object].modules[module].state {
        ModuleState::FireWeapon {
            weapon: Some(weapon),
            ..
        } => {
            weapon.load_ammo_now(template, now, false);
            weapon.get_status(now) == crate::weapon::WeaponStatus::ReadyToFire
        }
        _ => unreachable!("the collision weapon just stored"),
    };
    if !ready {
        // `privateFireWeapon` asks for assistance before it checks whether
        // the weapon is ready; a ready shot gets the same request from
        // `fire_weapon_at_object` below.
        if template.request_assist_range != 0.0 {
            request_assistance(list, ctx, object, other, template)?;
        }
        return Ok(());
    }
    // Fire the stored weapon through the set path so it uses that weapon's
    // current barrel and applies the original's barrel and clip accounting
    // (`reference/ea-Weapon.cpp:2601-2649`). The real set is put back after
    // the shot; a collision weapon is not one of its slots.
    let set = find_weapon_template_set(
        &ctx.things.templates[list.objects[object].template],
        list.objects[object].weapon_set_flags,
    );
    let collision_weapon = match &mut list.objects[object].modules[module].state {
        ModuleState::FireWeapon { weapon, .. } => weapon
            .take()
            .expect("the collision weapon just became ready"),
        _ => unreachable!("the collision weapon just became ready"),
    };
    let installed = crate::weapon::WeaponSet {
        made: true,
        set,
        weapons: [Some(collision_weapon), None, None],
        current: 0,
        lock: crate::weapon::WeaponLock::NotLocked,
        firing_tracker: list.objects[object].weapon_set.firing_tracker.clone(),
    };
    let saved = std::mem::replace(&mut list.objects[object].weapon_set, installed);
    let result = crate::weapon::fire_weapon_at_object(list, ctx, object, 0, other);
    let mut fired = std::mem::replace(&mut list.objects[object].weapon_set, saved);
    // The firing tracker belongs to the object, not to the temporary set.
    list.objects[object].weapon_set.firing_tracker = std::mem::take(&mut fired.firing_tracker);
    let [collision_weapon, _, _] = fired.weapons;
    let ModuleState::FireWeapon { weapon, .. } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("the collision weapon just fired");
    };
    *weapon = collision_weapon;
    result.map(|_| ())
}

/// `Object::onCollide`: each collide module, in module order, while the
/// object has not stopped colliding.
pub(crate) fn on_collide(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    other: usize,
    _cinfo: &CollideLocAndNormal,
) -> io::Result<()> {
    let nuggets = &ctx.things.templates[list.objects[object].template].behavior_modules;
    for module in 0..list.objects[object].modules.len() {
        let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
            continue;
        };
        // The interface bit is the name's test for every registered
        // behavior, read without the name.
        let collide = nuggets[i].interfaces & MODULEINTERFACE_COLLIDE != 0;
        debug_assert_eq!(
            collide,
            is_collide_module(&nuggets[i].name),
            "a collide's interface"
        );
        if !collide {
            continue;
        }
        let name = nuggets[i].name.as_slice();
        if list.objects[object].status & OBJECT_STATUS_NO_COLLISIONS != 0 {
            break;
        }
        // OpenContain::onCollide takes in only an AI object trying to
        // enter, and scripts send units only into what has a contain; a
        // parachute minds only the ground.
        if nuggets[i].is_contain() {
            crate::contain::on_collide(list, ctx, object, other)?;
            continue;
        }
        if name == b"PrisonBehavior" || name == b"PropagandaCenterBehavior" {
            continue;
        }
        // ToppleUpdate::onCollide: a crusher above level 1 topples it,
        // away from the crusher across the ground, at the crusher's speed
        // (none without physics).
        if name == b"ToppleUpdate" {
            if ctx.things.templates[list.objects[other].template].crusher_level > 1 {
                let (me, them) = (list.objects[object].position, list.objects[other].position);
                let direction = [me[0] - them[0], me[1] - them[1], 0.0];
                let vel = crate::physics::physics_module(list, ctx, other).map_or([0.0; 3], |p| {
                    match &list.objects[other].modules[p].state {
                        ModuleState::Physics(physics) => physics.vel,
                        _ => unreachable!("a physics module"),
                    }
                });
                // The inlined `Coord3D::length` adds y² and z² before x²
                // (`0x6bf0e0`-`0x6bf0fc`).
                let speed = ((vel[1] * vel[1] + vel[2] * vel[2]) + vel[0] * vel[0]).sqrt();
                crate::topple::topple_object(list, ctx, object, direction, speed, 0)?;
            }
            continue;
        }
        // Each crate module's own `isValidToExecute`, not just the base one:
        // a stock unit lists several, and one that does not accept this
        // target must not stop the later ones or reach the unported stop.
        if crate_data(&ctx.things.module_data[nuggets[i].data].data).is_some()
            && !module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            )
        {
            continue;
        }
        // ConvertToCarBombCrateCollide::executeCrateBehavior and
        // ConvertToHijackedVehicleCrateCollide::executeCrateBehavior: their
        // own isValidToExecute comes first. With an AI only its goal object is
        // converted; without one any valid target is. A true result consumes
        // the crate through the base CrateCollide::onCollide path.
        if name == b"ConvertToCarBombCrateCollide"
            || name == b"ConvertToHijackedVehicleCrateCollide"
        {
            if !module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) {
                continue;
            }
            let used_up = if name == b"ConvertToCarBombCrateCollide" {
                execute_car_bomb_crate(list, ctx, object, other)?
            } else {
                execute_hijack_crate(list, ctx, object, other)?
            };
            if used_up {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if name == b"SabotageCommandCenterCrateCollide"
            || name == b"SabotageSuperweaponCrateCollide"
        {
            if !module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) {
                continue;
            }
            if execute_sabotage_recharge_crate(list, ctx, object, other)? {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if let ModuleData::SabotageSupplyCenterCrateCollide(d) =
            &ctx.things.module_data[nuggets[i].data].data
        {
            if module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) && execute_sabotage_supply_center_crate(list, ctx, object, other, d)?
            {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if let ModuleData::SabotagePowerPlantCrateCollide(d) =
            &ctx.things.module_data[nuggets[i].data].data
        {
            if module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) && execute_sabotage_power_plant_crate(list, ctx, object, other, d)?
            {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if let ModuleData::SabotageInternetCenterCrateCollide(d) =
            &ctx.things.module_data[nuggets[i].data].data
        {
            if module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) && execute_sabotage_internet_center_crate(list, ctx, object, other, d)?
            {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if let ModuleData::SabotageMilitaryFactoryCrateCollide(d) =
            &ctx.things.module_data[nuggets[i].data].data
        {
            if module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) && execute_sabotage_military_factory_crate(list, ctx, object, other, d)?
            {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if let ModuleData::SabotageSupplyDropzoneCrateCollide(d) =
            &ctx.things.module_data[nuggets[i].data].data
        {
            if module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) && execute_sabotage_supply_dropzone_crate(list, ctx, object, other, d)?
            {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if name == b"SabotageFakeBuildingCrateCollide" {
            if module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) && execute_sabotage_fake_building_crate(list, ctx, object, other)?
            {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if let ModuleData::SalvageCrateCollide(d) = &ctx.things.module_data[nuggets[i].data].data {
            if module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) && execute_salvage_crate(list, ctx, other, d)?
            {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if let ModuleData::UnitCrateCollide(d) = &ctx.things.module_data[nuggets[i].data].data {
            if module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) && execute_unit_crate(list, ctx, other, d)?
            {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if let ModuleData::VeterancyCrateCollide(d) = &ctx.things.module_data[nuggets[i].data].data
        {
            if module_would_like_to_collide_with(
                list,
                ctx,
                object,
                other,
                name,
                &ctx.things.module_data[nuggets[i].data].data,
            ) && execute_veterancy_crate(list, ctx, object, other, d)?
            {
                crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            }
            continue;
        }
        if name == b"SquishCollide" {
            squish_collide(list, ctx, object, other)?;
            continue;
        }
        if name == b"RailroadBehavior" {
            crate::railroad::on_collide(list, ctx, object, module, other)?;
            continue;
        }
        if name == b"PhysicsBehavior" {
            crate::physics::on_collide(list, ctx, object, module, other)?;
            continue;
        }
        if let ModuleData::MinefieldBehavior(d) = &ctx.things.module_data[nuggets[i].data].data {
            crate::minefield::on_collide(list, ctx, object, module, other, d)?;
            continue;
        }
        // MoneyCrateCollide::executeCrateBehavior: the crate pays the
        // player that touched it (its first upgrade found once and for all,
        // a function `static`, may add to that) and is gone. Its effects
        // and sound are the client's.
        if let ModuleData::MoneyCrateCollide(d) = &ctx.things.module_data[nuggets[i].data].data {
            let player = controlling_player(list, ctx, other);
            let mut money = d.money_provided;
            for pair in &d.upgrade_boost {
                let mask = *list.money_crate_boost_upgrade.get_or_insert_with(|| {
                    ctx.upgrades
                        .find(&pair.upgrade_type, ctx.name_keys)
                        .map(crate::upgrade::template_mask)
                });
                if mask.is_some_and(|m| ctx.players.players[player].upgrades_completed & m != 0) {
                    money = money.wrapping_add(pair.amount as u32);
                    break;
                }
            }
            let p = &mut ctx.players.players[player];
            p.money = p.money.wrapping_add(money);
            p.money_earned = p.money_earned.wrapping_add(money as i32);
            // Its pickup sound on the picker.
            crate_sound(list, other, "CrateMoney");
            crate_used_up(list, ctx, object, other, nuggets[i].data)?;
            continue;
        }
        // FireWeaponCollide::onCollide: shouldFireWeapon passes with all
        // the required status and none of the forbidden ones (m_everFired
        // is never written, so FireOnce never stops a collision), then a
        // weapon loaded for the shot fires at what was touched.
        if let ModuleData::FireWeaponCollide(d) = &ctx.things.module_data[nuggets[i].data].data {
            let status = list.objects[object].status;
            if status & d.required_status != d.required_status || status & d.forbidden_status != 0 {
                continue;
            }
            let weapons = ctx.weapons;
            // `FireWeaponCollide`'s constructor allocates a weapon even
            // without a template; `Weapon::Weapon` then dereferences the
            // null template (`reference/ea-Weapon.cpp:1761`, from
            // `reference/ea-FireWeaponCollide.cpp:57-63`) and crashes. The
            // port fires nothing instead.
            let Some(template) = d.collide_weapon.and_then(|key| weapons.get(key)) else {
                continue;
            };
            if self_reloading_single_shot(list, ctx, object, template)? {
                fire_persistent_collide_weapon(list, ctx, object, module, template, other)?;
            } else {
                if template.request_assist_range != 0.0 {
                    request_assistance(list, ctx, object, other, template)?;
                }
                crate::weapon::fire_temp_weapon_at_object(list, ctx, object, template, other)?;
            }
            continue;
        }
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "{}'s onCollide is not ported",
                String::from_utf8_lossy(name)
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(x: u32, y: u32, angle: u32, major: f32, minor: f32) -> CollideInfo {
        CollideInfo {
            position: [f32::from_bits(x), f32::from_bits(y), 78.0],
            geom: GeometryInfo {
                geometry_type: 2,
                is_small: false,
                height: 10.0,
                major_radius: major,
                minor_radius: minor,
            },
            angle: f32::from_bits(angle),
        }
    }

    /// In 12-11-35 at frame 9627 Technical 584 trails Scorpion 683, one
    /// corner a hair inside the Scorpion's box with `Real` sines. Retail
    /// multiplies the unrounded `FSIN` (`0x51a460`, `0x51a520`), so the
    /// corner falls just outside and the two do not collide.
    #[test]
    fn rect_rect_uses_the_unrounded_sine_like_retail() {
        let scorpion = boxed(0x4503_C2FB, 0x4500_913C, 0x3EEC_7903, 14.0, 9.0);
        let technical = boxed(0x4502_153B, 0x44FF_76D5, 0x3EEC_7653, 16.0, 8.0);
        let mut cinfo = CollideLocAndNormal::default();
        assert!(!xy_rect_rect(&scorpion, &technical, &mut cinfo));
        assert!(!xy_rect_rect(&technical, &scorpion, &mut cinfo));
    }

    /// In crafted s7-tournamenta-2v2 at frame 22298 sinking debris 6531, a
    /// sphere of radius 1 at z 7.1249995, touches box 14, whose bottom is at
    /// 8.125. `az + r` rounds to the bottom, so the slice there has radius
    /// `fsqrt(1 - 1.0000005^2)`, NaN. Retail's `test ah,0x41` compares take
    /// the unordered result as inside, so the two collide and the debris's
    /// physics wakes at 22299.
    #[test]
    fn a_sphere_sliced_past_its_edge_touches_a_box_as_retail_compares_nan() {
        let debris = CollideInfo {
            position: [2247.8303, 2478.221, f32::from_bits(0x40E3_FFFF)],
            geom: GeometryInfo {
                geometry_type: SPHERE,
                is_small: true,
                height: 1.0,
                major_radius: 1.0,
                minor_radius: 1.0,
            },
            angle: 0.0,
        };
        let building = CollideInfo {
            position: [2255.6282, 2473.847, 8.125],
            geom: GeometryInfo {
                geometry_type: 2,
                is_small: false,
                height: 30.0,
                major_radius: 23.0,
                minor_radius: 21.0,
            },
            angle: 0.0,
        };
        assert_eq!(debris.position[2] + 1.0, building.position[2]);
        let mut cinfo = CollideLocAndNormal::default();
        assert!(collide_test(&debris, &building, &mut cinfo));
        assert!(cinfo.loc[0].is_nan() && cinfo.loc[1].is_nan());
    }

    /// `on_collide` reads the collide interface bit for the module's name:
    /// they agree for every registered behavior.
    #[test]
    fn a_behavior_collides_by_its_interface_exactly_when_its_name_says_so() {
        use oxide_hour_data::module::{ModuleType, MODULES};
        for module in MODULES {
            if module.module_type == ModuleType::Behavior {
                assert_eq!(
                    module.interfaces & MODULEINTERFACE_COLLIDE != 0,
                    is_collide_module(module.name.as_bytes()),
                    "{}",
                    module.name
                );
            }
        }
    }
}
