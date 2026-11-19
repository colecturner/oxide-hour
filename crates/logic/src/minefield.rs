// Based on EA's GenerateMinefieldBehavior.cpp, MinefieldBehavior.cpp,
// Geometry.cpp, PartitionManager.cpp, Thing.cpp and TerrainLogic.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Minefields: `GenerateMinefieldBehavior`, whose upgrade places mines
//! around its object, and the `MinefieldBehavior` state of each mine.
use crate::art::Matrix3D;
use crate::module::ModuleState;
use crate::object::{new_object, NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use crate::partition::real_to_int_ceil;
use crate::terrain::ground_height;
use crate::update::{UpdateRef, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data, template_mask};
use iron_dunes_core::fast_math::{fast_float2long_round, fast_float_floor};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::global_data::GlobalData;
use iron_dunes_data::module::{
    GenerateMinefieldBehaviorModuleData, MinefieldBehaviorModuleData, ModuleData,
};
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use iron_dunes_data::weapon::WEAPON_ANTI_MINE;
use std::io;

const PI: f32 = std::f32::consts::PI;

/// `MAX_IMMUNITY`.
const MAX_IMMUNITY: usize = 3;

/// The `GlobalData` values minefields, physics and locomotors read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinefieldGlobals {
    /// `m_standardMinefieldDistance`, which `DistanceAroundObject`
    /// defaults to.
    pub standard_minefield_distance: f32,
    /// `m_standardMinefieldDensity`, which `MinesPerSquareFoot` defaults
    /// to.
    pub standard_minefield_density: f32,
    pub gravity: f32,
    /// `m_groundStiffness`, for bounces.
    pub ground_stiffness: f32,
    pub structure_stiffness: f32,
    /// `m_movementPenaltyDamageState`: from this damage state on, a
    /// locomotor uses its damaged values.
    pub movement_penalty_damage_state: u8,
    /// `m_MultipleFactory`: how much each further factory shortens a
    /// unit's build time, unless zero.
    pub multiple_factory: f32,
    /// `LowEnergyPenaltyModifier`, `MinLowEnergyProductionSpeed` and
    /// `MaxLowEnergyProductionSpeed`.
    pub low_energy_penalty_modifier: f32,
    pub min_low_energy_production_speed: f32,
    pub max_low_energy_production_speed: f32,
    /// `m_MinDistFromEdgeOfMapForBuild`.
    pub min_dist_from_edge_of_map_for_build: f32,
    /// `m_allowedHeightVariationForBuilding`.
    pub allowed_height_variation_for_building: f32,
    /// `m_SupplyBuildBorder`.
    pub supply_build_border: f32,
    /// `m_maxLineBuildObjects`: the most objects a line build tiles.
    pub max_line_build_objects: i32,
    /// `m_weaponBonusSet`.
    pub weapon_bonus_set: iron_dunes_data::weapon::WeaponBonusSet,
    /// `m_historicDamageLimit`, in frames.
    pub historic_damage_limit: u32,
}

impl MinefieldGlobals {
    pub fn new(global: &GlobalData) -> Self {
        Self {
            standard_minefield_distance: global.standard_minefield_distance,
            standard_minefield_density: global.standard_minefield_density,
            gravity: global.gravity,
            ground_stiffness: global.ground_stiffness,
            structure_stiffness: global.structure_stiffness,
            movement_penalty_damage_state: global.movement_penalty_damage_state as u8,
            multiple_factory: global.multiple_factory,
            low_energy_penalty_modifier: global.low_energy_penalty_modifier,
            min_low_energy_production_speed: global.min_low_energy_production_speed,
            max_low_energy_production_speed: global.max_low_energy_production_speed,
            min_dist_from_edge_of_map_for_build: global.min_dist_from_edge_of_map_for_build,
            allowed_height_variation_for_building: global.allowed_height_variation_for_building,
            supply_build_border: global.supply_build_border,
            max_line_build_objects: global.max_line_build_objects,
            weapon_bonus_set: global.weapon_bonus_set,
            historic_damage_limit: global.historic_damage_limit,
        }
    }
}

/// A `GenerateMinefieldBehavior`'s state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GenerateMinefield {
    pub target: [f32; 3],
    pub generated: bool,
    pub has_target: bool,
    pub upgraded: bool,
    /// `m_mineList`: the mines placed, if upgradable.
    pub mine_list: Vec<ObjectId>,
}

/// `MIN_HEALTH`: detonation never puts a mine's health below this, since it
/// probably heals itself.
const MIN_HEALTH: f32 = 0.1;

/// A `MinefieldBehavior`'s state.
#[derive(Debug, Clone, PartialEq)]
pub struct Minefield {
    pub next_death_check_frame: u32,
    pub scoot_frames_left: u32,
    pub scoot_vel: [f32; 3],
    pub scoot_accel: [f32; 3],
    pub ignore_damage: bool,
    pub regenerates: bool,
    pub draining: bool,
    pub virtual_mines_remaining: u32,
    /// `m_immunes`: each object and its collide time.
    pub immunes: [(ObjectId, u32); MAX_IMMUNITY],
    /// `m_detonators`: each object that set it off, and where.
    pub detonators: Vec<(ObjectId, [f32; 3])>,
}

impl Minefield {
    /// The constructor's state.
    pub(crate) fn new(data: &MinefieldBehaviorModuleData) -> Self {
        Self {
            next_death_check_frame: 0,
            scoot_frames_left: 0,
            scoot_vel: [0.0; 3],
            scoot_accel: [0.0; 3],
            ignore_damage: false,
            regenerates: data.regenerates,
            draining: false,
            virtual_mines_remaining: data.num_virtual_mines,
            immunes: [(INVALID_ID, 0); MAX_IMMUNITY],
            detonators: Vec::new(),
        }
    }
}

/// `OBJECT_STATUS_IS_ATTACKING`.
const OBJECT_STATUS_IS_ATTACKING: u128 = 1 << 23;

/// `MinefieldBehavior::onCollide`: nothing for a missing or effectively
/// dead object, or once no virtual mines are left. An immune object has
/// its collide time noted. Workers do not set it off unless they
/// detonate it, nor do objects whose relationship it is not set off by,
/// nor anything while it scoots. A unit attacking with an anti-mine
/// weapon and a goal object is clearing mines: it gains or refreshes
/// immunity and wakes the mine, even if this is not the mine it is
/// clearing, and no detonation follows. An object that set it off before
/// and has moved less than the repeat threshold since does not;
/// otherwise its place is noted, and the mine detonates at the nearest
/// point of its footprint.
pub(crate) fn on_collide(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    other: usize,
    data: &MinefieldBehaviorModuleData,
) -> io::Result<()> {
    if list.objects[other].effectively_dead {
        return Ok(());
    }
    let now = ctx.frame;
    let other_id = list.objects[other].id;
    if minefield(list, object, module).virtual_mines_remaining == 0 {
        return Ok(());
    }
    if let Some(immune) = minefield(list, object, module)
        .immunes
        .iter_mut()
        .find(|(id, _)| *id == other_id)
    {
        immune.1 = now;
        return Ok(());
    }
    let them = &list.objects[other];
    let thing = &ctx.things.templates[them.template];
    let worker = kind_of!(thing, "INFANTRY") && kind_of!(thing, "DOZER");
    let attacking = them.status & OBJECT_STATUS_IS_ATTACKING != 0;
    let ai = crate::pathfind::ai_module(list, other);
    let position = them.position;
    if !data.workers_detonate && worker {
        return Ok(());
    }
    let relationship = crate::contain::relationship(list, ctx, object, other);
    if data.detonated_by & (1 << relationship as u32) == 0 {
        return Ok(());
    }
    if minefield(list, object, module).scoot_frames_left > 0 {
        return Ok(());
    }
    // Things clearing mines are immune to detonation, even if this is not
    // the mine they are trying to clear. They must have a real mine or
    // position to clear, so an attack without a goal object grants none.
    if attacking && is_clearing_mines(list, ctx, other) {
        if let Some(ai) = ai {
            let goal = crate::ai::attack::goal_object(list, other, ai);
            if goal != INVALID_ID {
                let m = minefield(list, object, module);
                let stored = if let Some(immune) = m
                    .immunes
                    .iter_mut()
                    .find(|(id, _)| *id == INVALID_ID || *id == other_id)
                {
                    immune.0 = other_id;
                    immune.1 = now;
                    true
                } else {
                    false
                };
                if stored {
                    let sleep = calc_sleep_time(minefield(list, object, module), data, now);
                    set_wake_frame(list, ctx, object, module, sleep);
                }
                return Ok(());
            }
        }
    }
    let m = minefield(list, object, module);
    if let Some(at) = m.detonators.iter_mut().find(|(id, _)| *id == other_id) {
        let (dx, dy, dz) = (
            position[0] - at.1[0],
            position[1] - at.1[1],
            position[2] - at.1[2],
        );
        let thresh = data.repeat_detonate_move_thresh;
        if dx * dx + dy * dy + dz * dz <= thresh * thresh {
            return Ok(());
        }
        at.1 = position;
    } else {
        m.detonators.push((other_id, position));
    }
    let mut at = list.objects[other].position;
    let o = &list.objects[object];
    clip_point_to_footprint(
        &ctx.things.templates[o.template].geometry,
        o.position,
        &mut at,
    );
    detonate_once(list, ctx, object, module, data, at)
}

/// `GeometryInfo::clipPointToFootprint`.
fn clip_point_to_footprint(geometry: &GeometryInfo, center: [f32; 3], at: &mut [f32; 3]) {
    if GEOMETRY_NAMES[geometry.geometry_type] == "BOX" {
        let (major, minor) = (geometry.major_radius, geometry.minor_radius);
        at[0] = at[0].clamp(center[0] - major, center[0] + major);
        at[1] = at[1].clamp(center[1] - minor, center[1] + minor);
    } else {
        let (dx, dy) = (at[0] - center[0], at[1] - center[1]);
        let radius = (dx * dx + dy * dy).sqrt();
        if radius > geometry.major_radius {
            let ratio = geometry.major_radius / radius;
            at[0] = center[0] + dx * ratio;
            at[1] = center[1] + dy * ratio;
        }
    }
}

/// `MinefieldBehavior::detonateOnce`: its weapon goes off at the position
/// and a virtual mine is used up. With none left that do not regenerate it
/// is destroyed; otherwise the health falls to match the mines left (at
/// least [`MIN_HEALTH`]), through normal damage so that healing works. With
/// none left, it is masked. Then its object creation list.
fn detonate_once(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MinefieldBehaviorModuleData,
    position: [f32; 3],
) -> io::Result<()> {
    if let Some(key) = data.detonation_weapon {
        let weapons = ctx.weapons;
        let template = weapons.get(key).expect("a weapon's template");
        crate::weapon::fire_temp_weapon_at_position(list, ctx, object, template, position)?;
    }
    let m = minefield(list, object, module);
    m.virtual_mines_remaining = m.virtual_mines_remaining.saturating_sub(1);
    let (left, regenerates) = (m.virtual_mines_remaining, m.regenerates);
    if !regenerates && left == 0 {
        crate::destroy::destroy_object(list, ctx, object)?;
    } else {
        let percent = left as f32 / data.num_virtual_mines as f32;
        let health = crate::body::health(&list.objects[object]);
        let desired = (percent * crate::body::max_health(&list.objects[object])).max(MIN_HEALTH);
        let amount = health - desired;
        if amount > 0.0 {
            minefield(list, object, module).ignore_damage = true;
            damage_itself(list, ctx, object, amount)?;
            minefield(list, object, module).ignore_damage = false;
        }
    }
    set_masked(list, object, left == 0);
    crate::ocl::create(list, ctx, data.ocl, object, Some(object), 0)?;
    Ok(())
}

/// `MinefieldBehavior::disarm`: one that does not regenerate is destroyed;
/// the other keeps [`MIN_HEALTH`] and no mines, and is masked.
pub(crate) fn disarm(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if !minefield(list, object, module).regenerates {
        return crate::destroy::destroy_object(list, ctx, object);
    }
    let amount = crate::body::health(&list.objects[object]) - MIN_HEALTH;
    minefield(list, object, module).ignore_damage = true;
    damage_itself(list, ctx, object, amount)?;
    let m = minefield(list, object, module);
    m.ignore_damage = false;
    m.virtual_mines_remaining = 0;
    set_masked(list, object, true);
    Ok(())
}

/// The mine's own unresistable damage, which does not kill it. (The
/// original's death type is `DEATH_NONE`.)
fn damage_itself(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    amount: f32,
) -> io::Result<()> {
    let info = crate::body::DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|&n| n == "UNRESISTABLE")
            .expect("the unresistable damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|&n| n == "NORMAL")
            .expect("the normal death type"),
        source: Some(object),
        amount,
        kill: false,
        status_type: 0,
    };
    crate::body::attempt_damage(list, ctx, object, &info)
}

/// `OBJECT_STATUS_MASKED`. The rubble model condition is the drawable's.
fn set_masked(list: &mut ObjectList, object: usize, masked: bool) {
    let bit = status_bit!("MASKED");
    if masked {
        list.objects[object].status |= bit;
    } else {
        list.objects[object].status &= !bit;
    }
}

/// `MinefieldBehavior::onDamage` (and `onHealing`): unless it is its own
/// detonation, the virtual mines follow the health: rounded up, or down if
/// healing. Too few gain mines; too many detonate at the mine one by one,
/// unless draining merely loses them. With none left a mine that
/// regenerates keeps [`MIN_HEALTH`], and it is masked.
pub(crate) fn on_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MinefieldBehaviorModuleData,
    damage_type: usize,
    source: Option<usize>,
) -> io::Result<()> {
    if minefield(list, object, module).ignore_damage {
        return Ok(());
    }
    let healing = DAMAGE_TYPE_NAMES[damage_type] == "HEALING";
    let own_drain = source == Some(object) && DAMAGE_TYPE_NAMES[damage_type] == "UNRESISTABLE";
    loop {
        let expected = data.num_virtual_mines as f32 * crate::body::health(&list.objects[object])
            / crate::body::max_health(&list.objects[object]);
        let expected = if healing {
            fast_float2long_round(fast_float_floor(expected))
        } else {
            real_to_int_ceil(expected)
        };
        let expected = expected.min(data.num_virtual_mines as i32);
        let m = minefield(list, object, module);
        let remaining = m.virtual_mines_remaining as i32;
        if remaining < expected {
            m.virtual_mines_remaining = expected as u32;
        } else if remaining > expected {
            if m.draining && own_drain {
                m.virtual_mines_remaining -= 1;
            } else {
                let at = list.objects[object].position;
                detonate_once(list, ctx, object, module, data, at)?;
            }
        } else {
            break;
        }
    }
    let m = minefield(list, object, module);
    let (left, regenerates) = (m.virtual_mines_remaining, m.regenerates);
    if left == 0 {
        let health = crate::body::health(&list.objects[object]);
        if regenerates && health < MIN_HEALTH {
            let o = &mut list.objects[object];
            let thing = &ctx.things.templates[o.template];
            // Raised to a positive minimum, it is not rubble.
            let _ = crate::body::internal_change_health(o, thing, &ctx.body, MIN_HEALTH - health);
        }
    }
    set_masked(list, object, left == 0);
    Ok(())
}

/// `AIUpdateInterface::isClearingMines`: attacking with a current weapon
/// that has the anti-mine bit. The goal object is checked separately.
fn is_clearing_mines(list: &ObjectList, ctx: &NewObjectContext<'_>, other: usize) -> bool {
    if list.objects[other].status & OBJECT_STATUS_IS_ATTACKING == 0 {
        return false;
    }
    let Some(weapon) = crate::ai::attack::current_weapon_template(list, ctx, other) else {
        return false;
    };
    weapon.anti_mask & WEAPON_ANTI_MINE != 0
}

/// `setWakeFrame` of the mine's update module, in its own phase.
fn set_wake_frame(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    sleep: u32,
) {
    let made = &list.objects[object];
    let phase =
        made.modules[module].update_phase(&ctx.things.templates[made.template].behavior_modules);
    if made.modules[module].update.is_some() {
        list.sleepy_updates.set_wake_frame(
            &mut list.objects,
            UpdateRef { object, module },
            ctx.frame,
            sleep,
            phase,
        );
    }
}

/// `MinefieldBehavior::calcSleepTime`: every frame while draining, scooting
/// or tracking immunity; otherwise until its next check, if it has any.
fn calc_sleep_time(m: &Minefield, data: &MinefieldBehaviorModuleData, now: u32) -> u32 {
    if m.draining || m.scoot_frames_left > 0 || m.immunes.iter().any(|i| i.0 != INVALID_ID) {
        return UPDATE_SLEEP_NONE;
    }
    let mut sleep = UPDATE_SLEEP_FOREVER;
    if m.regenerates && data.stops_regen_after_creator_dies {
        sleep = sleep.min(m.next_death_check_frame.wrapping_sub(now));
    }
    sleep.max(1)
}

/// `MinefieldBehavior::update`: a scooting mine moves, always on the highest
/// layer and a little above a bridge, and lands at the end. Immunities of the
/// gone or those that stopped touching it expire. A mine whose creator has
/// died stops regenerating, stops healing and drains, by damage from itself.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MinefieldBehaviorModuleData,
) -> io::Result<u32> {
    let now = ctx.frame;
    let m = minefield(list, object, module);
    if m.scoot_frames_left > 0 {
        for i in 0..3 {
            m.scoot_vel[i] += m.scoot_accel[i];
        }
        let vel = m.scoot_vel;
        let left = m.scoot_frames_left;
        let o = &list.objects[object].position;
        let mut pt = [o[0] + vel[0], o[1] + vel[1], o[2] + vel[2]];
        let layer = crate::ai::highest_layer_for_destination(list, ctx, [pt[0], pt[1], 99999.0])?;
        crate::object::set_layer(list, ctx, object, layer)?;
        let mut ground = crate::ai::layer_height(list, ctx, pt[0], pt[1], layer)?;
        if layer != crate::object::LAYER_GROUND {
            // Slightly above the bridge, to account for fudge and sloppy art.
            ground += 1.0;
        }
        if pt[2] < ground || left <= 1 {
            pt[2] = ground;
        }
        crate::object::set_position(list, ctx, object, pt)?;
        minefield(list, object, module).scoot_frames_left -= 1;
    }
    for i in 0..MAX_IMMUNITY {
        let (id, time) = minefield(list, object, module).immunes[i];
        if id != INVALID_ID && (list.find(id).is_none() || now > time + 2) {
            minefield(list, object, module).immunes[i] = (INVALID_ID, 0);
        }
    }
    let m = minefield(list, object, module);
    if now >= m.next_death_check_frame && m.regenerates && data.stops_regen_after_creator_dies {
        m.next_death_check_frame = now + data.creator_death_check_rate;
        let producer = list.objects[object].producer;
        if producer != INVALID_ID
            && list
                .find(producer)
                .is_none_or(|p| list.objects[p].effectively_dead)
        {
            let m = minefield(list, object, module);
            m.regenerates = false;
            m.draining = true;
            crate::heal::stop_healing(list, ctx, object);
        }
    }
    if minefield(list, object, module).draining {
        let max = crate::body::max_health(&list.objects[object]);
        // Retail multiplies by the rounded reciprocal `1.0f/30` instead of
        // dividing (0x678663-0x67867d).
        let amount = max * data.health_percent_to_drain_per_second * (1.0 / 30.0);
        damage_itself(list, ctx, object, amount)?;
    }
    Ok(calc_sleep_time(minefield(list, object, module), data, now))
}

fn minefield(list: &mut ObjectList, object: usize, module: usize) -> &mut Minefield {
    let ModuleState::Minefield(m) = &mut list.objects[object].modules[module].state else {
        unreachable!("a MinefieldBehavior module");
    };
    m
}

fn geometry_type(geometry: &GeometryInfo) -> &'static str {
    GEOMETRY_NAMES[geometry.geometry_type]
}

/// `getBoundingCircleRadius`, which `calcBoundingStuff` keeps.
pub(crate) fn bounding_circle_radius(geometry: &GeometryInfo) -> f32 {
    match geometry_type(geometry) {
        "BOX" => (geometry.major_radius * geometry.major_radius
            + geometry.minor_radius * geometry.minor_radius)
            .sqrt(),
        _ => geometry.major_radius,
    }
}

/// `expandFootprint`.
fn expand_footprint(geometry: &mut GeometryInfo, radius: f32) {
    geometry.major_radius += radius;
    geometry.minor_radius += radius;
}

/// `GeometryInfo::getFootprintArea`: a box's four quadrants, otherwise
/// the circle of its bounding radius.
fn footprint_area(geometry: &GeometryInfo) -> f32 {
    if geometry_type(geometry) == "BOX" {
        4.0 * geometry.major_radius * geometry.minor_radius
    } else {
        let radius = bounding_circle_radius(geometry);
        PI * radius * radius
    }
}

/// `GeometryInfo::isPointInFootprint`: within a box's two radii, or a
/// circle's major radius, in the XY plane.
fn is_point_in_footprint(geometry: &GeometryInfo, center: [f32; 3], pt: [f32; 3]) -> bool {
    if geometry_type(geometry) == "BOX" {
        let within = |low: f32, value: f32, high: f32| low <= value && value <= high;
        within(
            center[0] - geometry.major_radius,
            pt[0],
            center[0] + geometry.major_radius,
        ) && within(
            center[1] - geometry.minor_radius,
            pt[1],
            center[1] + geometry.minor_radius,
        )
    } else {
        let dx = pt[0] - center[0];
        let dy = pt[1] - center[1];
        (dx * dx + dy * dy).sqrt() <= geometry.major_radius
    }
}

/// `GeometryInfo::makeRandomOffsetWithinFootprint`: a box draws each
/// axis once; a circle rejection-samples the square until inside its
/// radius (never re-deriving the footprint from its bounding radius).
fn make_random_offset_within_footprint(
    geometry: &GeometryInfo,
    pt: &mut [f32; 3],
    random: &mut Random,
) {
    if geometry_type(geometry) == "BOX" {
        pt[0] = random.real_f32(-geometry.major_radius, geometry.major_radius);
        pt[1] = random.real_f32(-geometry.minor_radius, geometry.minor_radius);
        pt[2] = 0.0;
    } else {
        let max_dist_sqr = geometry.major_radius * geometry.major_radius;
        loop {
            pt[0] = random.real_f32(-geometry.major_radius, geometry.major_radius);
            pt[1] = random.real_f32(-geometry.major_radius, geometry.major_radius);
            pt[2] = 0.0;
            let dist_sqr = pt[0] * pt[0] + pt[1] * pt[1];
            if dist_sqr <= max_dist_sqr {
                break;
            }
        }
    }
}

/// `isAnythingTooClose2D`: any mine already made is strictly closer than
/// the minimum spacing, in the XY plane.
fn anything_too_close_2d(
    list: &ObjectList,
    mines: &[usize],
    pos: [f32; 3],
    min_dist_sqr: f32,
) -> bool {
    mines.iter().any(|&mine| {
        let p = list.objects[mine].position;
        let (dx, dy) = (p[0] - pos[0], p[1] - pos[1]);
        dx * dx + dy * dy < min_dist_sqr
    })
}

/// `placeMinesInFootprint`: `ceil(density * area)` random points (at
/// least one) in the expanded footprint, points inside the object's
/// original footprint skipped, each new mine at least two mine radii from
/// the ones made before it after at most 100 tries (the original only
/// asserts when the retries run out).
#[allow(clippy::too_many_arguments)]
fn place_mines_in_footprint(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    target: [f32; 3],
    mine: usize,
    data: &GenerateMinefieldBehaviorModuleData,
    geometry: &GeometryInfo,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let area = footprint_area(geometry);
    let density = data.mines_per_square_foot(ctx.minefield.standard_minefield_density);
    let num_mines = real_to_int_ceil(density * area).max(1);
    let mine_radius = bounding_circle_radius(&ctx.things.templates[mine].geometry);
    let min_dist_sqr = (mine_radius * 2.0) * (mine_radius * 2.0);
    let mut made = Vec::new();
    for _ in 0..num_mines {
        let mut pt = [0.0; 3];
        let mut max_retry = 100;
        loop {
            make_random_offset_within_footprint(geometry, &mut pt, &mut *ctx.random);
            pt[0] += target[0];
            pt[1] += target[1];
            pt[2] += target[2];
            max_retry -= 1;
            if !anything_too_close_2d(list, &made, pt, min_dist_sqr) || max_retry <= 0 {
                break;
            }
        }
        if is_point_in_footprint(&list.objects[object].geometry, target, pt) {
            continue;
        }
        if let Some(placed) = place_mine_at(list, object, module, pt, mine, data, ctx)? {
            made.push(placed);
        }
    }
    Ok(())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

fn generate(list: &mut ObjectList, object: usize, module: usize) -> &mut GenerateMinefield {
    match &mut list.objects[object].modules[module].state {
        ModuleState::GenerateMinefield(state) => state,
        _ => unreachable!("a GenerateMinefieldBehavior module"),
    }
}

/// `placeMines`, once: rings of mines around the target (the object's
/// position unless given), from the object's footprint (or a mine's,
/// with one mine at the centre, when the interior is not skipped), each
/// ring a mine's diameter out, until past the distance around the
/// object. A box smart border (unless always circular) is laid along its
/// four edges; every other ring is a circle. A border-only field is one
/// ring at the object's footprint expanded by the distance around it.
/// Anything else fills the expanded footprint. The generation FX is a
/// client effect.
pub(crate) fn place_mines(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &GenerateMinefieldBehaviorModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let state = generate(list, object, module);
    if state.generated {
        return Ok(());
    }
    state.generated = true;
    let name = if state.upgraded {
        &data.mine_name_upgraded
    } else {
        &data.mine_name
    };
    // A missing mine is a debug crash, and no mines.
    let Some(mine) = ctx.things.find_index(name) else {
        return Ok(());
    };
    place_generated_mines(list, object, module, mine, data, ctx)?;
    // `FXList::doFXObj(d->m_genFX, obj)` once the mines are down.
    crate::fx_events::record_fx_obj(
        list,
        ctx,
        data.gen_fx,
        crate::fx_events::FxCause::MinefieldGenerated,
        object,
        0,
    );
    Ok(())
}

/// `placeMines`' placement: a smart border's rings out to the distance, or
/// a plain field's border or footprint.
fn place_generated_mines(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    mine: usize,
    data: &GenerateMinefieldBehaviorModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let state = generate(list, object, module);
    let target = if state.has_target {
        state.target
    } else {
        list.objects[object].position
    };
    if !data.smart_border {
        let distance = data.distance_around_object(ctx.minefield.standard_minefield_distance);
        let mut geometry = list.objects[object].geometry;
        expand_footprint(&mut geometry, distance);
        if data.border_only {
            if geometry_type(&geometry) == "BOX" && !data.always_circular {
                place_mines_around_rect(
                    list,
                    object,
                    module,
                    target,
                    geometry.major_radius,
                    geometry.minor_radius,
                    mine,
                    data,
                    ctx,
                )?;
            } else {
                place_mines_around_circle(
                    list,
                    object,
                    module,
                    target,
                    geometry.major_radius,
                    mine,
                    data,
                    ctx,
                )?;
            }
        } else {
            if data.always_circular {
                // `set(GEOMETRY_CYLINDER, false, 1, r, r)`.
                let radius = bounding_circle_radius(&geometry);
                geometry = GeometryInfo {
                    geometry_type: GEOMETRY_NAMES
                        .iter()
                        .position(|&n| n == "CYLINDER")
                        .unwrap(),
                    is_small: false,
                    height: 1.0,
                    major_radius: radius,
                    minor_radius: radius,
                };
            }
            place_mines_in_footprint(list, object, module, target, mine, data, &geometry, ctx)?;
        }
        return Ok(());
    }
    let mine_geometry = ctx.things.templates[mine].geometry;
    let mut geometry = list.objects[object].geometry;
    if !data.smart_border_skip_interior {
        geometry = mine_geometry;
        let _ = place_mine_at(list, object, module, target, mine, data, ctx)?;
    }
    if data.always_circular {
        // `set(GEOMETRY_CYLINDER, false, 1, r, r)`.
        let radius = bounding_circle_radius(&geometry);
        geometry = GeometryInfo {
            geometry_type: GEOMETRY_NAMES
                .iter()
                .position(|&n| n == "CYLINDER")
                .unwrap(),
            is_small: false,
            height: 1.0,
            major_radius: radius,
            minor_radius: radius,
        };
    }
    let mine_radius = bounding_circle_radius(&mine_geometry);
    let mine_diameter = mine_radius * 2.0;
    expand_footprint(&mut geometry, mine_radius);
    let distance = data.distance_around_object(ctx.minefield.standard_minefield_distance);
    loop {
        if geometry_type(&geometry) == "BOX" && !data.always_circular {
            place_mines_around_rect(
                list,
                object,
                module,
                target,
                geometry.major_radius,
                geometry.minor_radius,
                mine,
                data,
                ctx,
            )?;
        } else {
            place_mines_around_circle(
                list,
                object,
                module,
                target,
                geometry.major_radius,
                mine,
                data,
                ctx,
            )?;
        }
        expand_footprint(&mut geometry, mine_diameter);
        if bounding_circle_radius(&geometry) >= distance {
            return Ok(());
        }
    }
}

/// `GenerateMinefieldBehavior::update`: while not upgraded and upgradable,
/// every frame wakes next frame. Once generated, a completed
/// `Upgrade_ChinaEMPMines` replaces the tracked mines with the upgraded
/// ones: the module marks itself upgraded, destroys each live id in its
/// list, clears it, marks itself ungenerated and places the upgraded
/// mines. That frame returns next frame; the following one sleeps forever
/// because the module is upgraded. A field that was never generated has
/// nothing to replace.
pub(crate) fn update_generate_minefield(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &GenerateMinefieldBehaviorModuleData,
) -> io::Result<u32> {
    let (upgraded, generated) = {
        let state = generate(list, object, module);
        (state.upgraded, state.generated)
    };
    if upgraded || !d.upgradable {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if generated {
        let completed = ctx
            .upgrades
            .find(b"Upgrade_ChinaEMPMines", ctx.name_keys)
            .is_some_and(|upgrade| {
                list.objects[object].upgrades_completed & template_mask(upgrade) != 0
            });
        if completed {
            generate(list, object, module).upgraded = true;
            let mines = generate(list, object, module).mine_list.clone();
            for id in mines {
                // `findObjectByID` may no longer find an already destroyed
                // mine, which `destroyObject` then skips.
                if let Some(mine) = list.find(id) {
                    crate::destroy::destroy_object(list, ctx, mine)?;
                }
            }
            generate(list, object, module).mine_list.clear();
            generate(list, object, module).generated = false;
            place_mines(list, object, module, d, ctx)?;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `placeMinesAlongLine`: as many mines as a mine's diameter goes into the
/// line (at least one), from the start or one step in, through the end.
/// The count uses the retail fast ceiling, which adds one to an exact
/// multiple. Each point's height is the ground's, then it is moved by the
/// jitter.
#[allow(clippy::too_many_arguments)]
fn place_mines_along_line(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    pos_start: [f32; 3],
    pos_end: [f32; 3],
    mine: usize,
    skip_one_at_start: bool,
    data: &GenerateMinefieldBehaviorModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let dx = pos_end[0] - pos_start[0];
    let dy = pos_end[1] - pos_start[1];
    let len = (dx * dx + dy * dy).sqrt();
    let mine_radius = bounding_circle_radius(&ctx.things.templates[mine].geometry);
    let mine_diameter = mine_radius * 2.0;
    let mine_jitter = mine_radius * data.random_jitter;
    let num_mines = real_to_int_ceil(len / mine_diameter).max(1);
    let inc = len / num_mines as f32;
    let mut place = if skip_one_at_start { inc } else { 0.0 };
    while place <= len {
        let x = pos_start[0] + place * dx / len;
        let y = pos_start[1] + place * dy / len;
        let mut pt = [x, y, ground_height(ctx.terrain, x, y)];
        // offsetBySmallRandomAmount.
        pt[0] += ctx.random.real_f32(-mine_jitter, mine_jitter);
        pt[1] += ctx.random.real_f32(-mine_jitter, mine_jitter);
        let _ = place_mine_at(list, object, module, pt, mine, data, ctx)?;
        place += inc;
    }
    Ok(())
}

/// `makeCorner`: the object transform's translation is part of the result;
/// the original's `pos` argument is unused.
fn make_corner(transform: &Matrix3D, major_radius: f32, minor_radius: f32) -> [f32; 3] {
    transform.transform_vector([major_radius, minor_radius, 0.0])
}

/// `placeMinesAroundRect`: the four corners from the object's transform
/// (which is rotated, and translated to the object, as in the original),
/// then each edge from its end, skipping the first step so no corner is
/// placed twice. The `pos` argument is unused by the original's corner
/// construction.
#[allow(clippy::too_many_arguments)]
fn place_mines_around_rect(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    _pos: [f32; 3],
    major_radius: f32,
    minor_radius: f32,
    mine: usize,
    data: &GenerateMinefieldBehaviorModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let transform = crate::art::object_transform(list, object);
    let pt = [
        make_corner(&transform, major_radius, minor_radius),
        make_corner(&transform, -major_radius, minor_radius),
        make_corner(&transform, -major_radius, -minor_radius),
        make_corner(&transform, major_radius, -minor_radius),
    ];
    for (start, end) in [
        (pt[0], pt[1]),
        (pt[1], pt[2]),
        (pt[2], pt[3]),
        (pt[3], pt[0]),
    ] {
        place_mines_along_line(list, object, module, start, end, mine, true, data, ctx)?;
    }
    Ok(())
}

/// `placeMinesAroundCircle`: as many mines as a mine's diameter goes into
/// the circumference (at least one), evenly from angle 0 and each moved
/// by the jitter. Cos and Sin are the C library's `cosf` and `sinf`
/// here, so the points are provisional.
#[allow(clippy::too_many_arguments)]
fn place_mines_around_circle(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    pos: [f32; 3],
    radius: f32,
    mine: usize,
    data: &GenerateMinefieldBehaviorModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let circum = 2.0 * PI * radius;
    let mine_radius = bounding_circle_radius(&ctx.things.templates[mine].geometry);
    let mine_diameter = mine_radius * 2.0;
    let mine_jitter = mine_radius * data.random_jitter;
    let num_mines = real_to_int_ceil(circum / mine_diameter).max(1);
    let angle_inc = (2.0 * PI) / num_mines as f32;
    let angle_lim = (2.0 * PI) - angle_inc * 0.5;
    let mut angle = 0.0f32;
    while angle < angle_lim {
        let x = pos[0]
            + iron_dunes_core::fast_math::x87_mul_ext(
                radius,
                iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
            );
        let y = pos[1]
            + iron_dunes_core::fast_math::x87_mul_ext(
                radius,
                iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
            );
        let mut pt = [x, y, ground_height(ctx.terrain, x, y)];
        // offsetBySmallRandomAmount.
        pt[0] += ctx.random.real_f32(-mine_jitter, mine_jitter);
        pt[1] += ctx.random.real_f32(-mine_jitter, mine_jitter);
        let _ = place_mine_at(list, object, module, pt, mine, data, ctx)?;
        angle += angle_inc;
    }
    Ok(())
}

/// `placeMineAt`: the highest layer the point is on, used only to decide
/// whether the point is underwater or on a cliff cell; with a random
/// orientation; not mostly under a structure; made on the default team of
/// the object's controlling player, placed on the ground (the original
/// never changes a new mine's layer), with the object as its producer,
/// then scooted from it.
///
/// The structure check asks the partition manager for the structures that
/// the mine's footprint, shrunk by `SkipIfThisMuchUnderStructure`, would
/// collide with, from a 3D search 10% past its bounding sphere. A
/// partition that has not yet updated holds no objects in its cells, so
/// nothing is found then; a new game runs that after all the map objects
/// are made.
fn place_mine_at(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    pt: [f32; 3],
    mine: usize,
    data: &GenerateMinefieldBehaviorModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<Option<usize>> {
    let layer = crate::ai::highest_layer_for_destination(list, ctx, [pt[0], pt[1], 99999.0])?;
    if layer == crate::object::LAYER_GROUND {
        if let Some(terrain) = ctx.terrain {
            if terrain.is_underwater(pt[0], pt[1])? || terrain.is_cliff_cell(pt[0], pt[1]) {
                return Ok(None);
            }
        }
    }
    let orient = ctx.random.real_f32(-PI, PI);

    // "Mostly" under a structure means its central part would overlap.
    let mut geom = ctx.things.templates[mine].geometry;
    let mine_radius = bounding_circle_radius(&geom);
    expand_footprint(
        &mut geom,
        mine_radius * -(1.0 - data.skip_if_this_much_under_structure),
    );
    let max_dist = crate::physics::bounding_sphere_radius(&geom) * 1.1;
    let in_range = crate::partition::objects_in_range_of_position_3d(list, pt, max_dist, |them| {
        Ok(kind_of!(
            &ctx.things.templates[list.objects[them].template],
            "STRUCTURE"
        ))
    })?;
    let would_collide = |them: usize| {
        let them = &list.objects[them];
        let this = crate::collide::CollideInfo {
            position: pt,
            geom,
            angle: orient,
        };
        let that = crate::collide::CollideInfo {
            position: them.position,
            geom: them.geometry,
            angle: them.orientation,
        };
        crate::collide::geom_collides_with_geom(&this, &that)
    };
    if in_range.into_iter().any(would_collide) {
        return Ok(None);
    }

    let player = controlling_player(list, ctx, object);
    let team = ctx.players.players[player]
        .default_team
        .ok_or_else(|| invalid("a minefield's player has no default team"))?;
    let made = new_object(list, ctx, mine, Some(team), 0)?;
    // `mine->setPosition(&pt); mine->setOrientation(orient);`
    crate::object::set_position(list, ctx, made, pt)?;
    crate::object::set_orientation(list, ctx, made, orient)?;
    let producer = list.objects[object].id;
    let producer_position = list.objects[object].position;
    let made_object = &mut list.objects[made];
    made_object.producer = producer;
    let land_mine = made_object
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Minefield(_)));
    if let Some(land_mine) = land_mine {
        set_scoot_parms(list, made, land_mine, producer_position, pt, ctx)?;
    }
    if data.upgradable {
        let id = list.objects[made].id;
        generate(list, object, module).mine_list.push(id);
    }
    Ok(Some(made))
}

/// `MinefieldBehavior::setScootParms`: a mine lower than its start falls
/// for at least the time a fall takes; with no time, or nowhere to go,
/// it is put on the ground at its end. Otherwise it starts at the start
/// and scoots there, decelerating, and wakes every frame.
fn set_scoot_parms(
    list: &mut ObjectList,
    index: usize,
    module: usize,
    start: [f32; 3],
    end: [f32; 3],
    ctx: &NewObjectContext<'_>,
) -> io::Result<()> {
    let Some(ModuleData::MinefieldBehavior(d)) = module_data(list, ctx, index, module) else {
        return Ok(());
    };
    let mut scoot_time = d.scoot_from_starting_point_time;
    let end_on_ground = [end[0], end[1], ground_height(ctx.terrain, end[0], end[1])];
    let gravity = ctx.minefield.gravity;
    if start[2] > end_on_ground[2] {
        let falling = (2.0 * (start[2] - end_on_ground[2]) / gravity.abs()).sqrt();
        scoot_time = scoot_time.max(real_to_int_ceil(falling) as u32);
    }
    let (dx, dy, dz) = (
        end_on_ground[0] - start[0],
        end_on_ground[1] - start[1],
        end_on_ground[2] - start[2],
    );
    let dist = (dx * dx + dy * dy).sqrt();
    if scoot_time == 0 || (dist <= 0.1 && dz.abs() <= 0.1) {
        // `Thing::setPosition`, which aligns a mine on the slope there.
        crate::object::set_position(list, ctx, index, end_on_ground)?;
        if let ModuleState::Minefield(m) = &mut list.objects[index].modules[module].state {
            m.scoot_frames_left = 0;
        }
        return Ok(());
    }
    let t = scoot_time as f32;
    let speed = dist / t;
    let accel = (2.0 * (dist - speed * t) / (t * t)).abs();
    let (dx_norm, dy_norm) = if dist <= 0.1 {
        (0.0, 0.0)
    } else {
        (dx / dist, dy / dist)
    };
    crate::object::set_position(list, ctx, index, start)?;
    let made = &mut list.objects[index];
    if let ModuleState::Minefield(m) = &mut made.modules[module].state {
        m.scoot_vel[0] = dx_norm * speed;
        m.scoot_vel[1] = dy_norm * speed;
        m.scoot_accel = [-dx_norm * accel, -dy_norm * accel, gravity];
        m.scoot_frames_left = scoot_time;
    }
    // calcSleepTime, while scooting.
    let phase =
        made.modules[module].update_phase(&ctx.things.templates[made.template].behavior_modules);
    if made.modules[module].update.is_some() {
        list.sleepy_updates.set_wake_frame(
            &mut list.objects,
            UpdateRef {
                object: index,
                module,
            },
            ctx.frame,
            UPDATE_SLEEP_NONE,
            phase,
        );
    }
    Ok(())
}
