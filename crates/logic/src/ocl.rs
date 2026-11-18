// Based on EA's OCLUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `OCLUpdate`: an object creation list run at random intervals, while
//! the object is built and (if faction triggered) a playable side
//! controls it.
use crate::ai::{highest_layer_for_destination, layer_height};
use crate::ai_player::potential_collisions;
use crate::art::Matrix3D;
use crate::body::DamageInfo;
use crate::build_assistant::ANY_Z_DELTA;
use crate::game_logic::is_kind_of;
use crate::module::{ModuleKind, ModuleState};
use crate::object::{
    new_object, set_orientation, set_position, set_transform_matrix, NewObjectContext, ObjectList,
    INVALID_ID, LAYER_GROUND, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{real_to_int, real_to_int_ceil, real_to_int_floor};
use crate::pathfind::{add_object_to_pathfind_map, ai_module, maximum_pathfind_extent, CellType};
use crate::physics::{
    apply_force, physics_module, set_pitch_yaw_roll_rates, Physics, ALLOW_BOUNCE, ALLOW_TO_FALL,
};
use crate::terrain::ground_height;
use crate::update::{UpdateRef, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_core::fast_math::{x87_mul_ext, x87_sin_cos_ext};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{ModuleData, OclUpdateModuleData};
use iron_dunes_data::ocl::{
    ApplyRandomForceNugget, DeliverPayloadNugget, GenericNugget, OclNugget,
};
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use std::f32::consts::{PI, TAU};
use std::io;

/// `DebrisDisposition`.
const LIKE_EXISTING: u32 = 0x01;
const ON_GROUND_ALIGNED: u32 = 0x02;
const SEND_IT_FLYING: u32 = 0x04;
const SEND_IT_UP: u32 = 0x08;
const SEND_IT_OUT: u32 = 0x10;
const RANDOM_FORCE: u32 = 0x20;
const FLOATING: u32 = 0x40;
const INHERIT_VELOCITY: u32 = 0x80;
const WHIRLING: u32 = 0x100;

/// `DISABLED_DEFAULT`.
const DISABLED_DEFAULT: usize = 0;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// `OCLUpdate`'s state.
#[derive(Debug, Clone, PartialEq)]
pub struct OclUpdate {
    /// `m_nextCreationFrame`, 0 until the timer first starts.
    pub next_creation_frame: u32,
    pub timer_started_frame: u32,
    pub is_faction_neutral: bool,
    pub current_player_color: u32,
}

impl Default for OclUpdate {
    fn default() -> Self {
        Self {
            next_creation_frame: 0,
            timer_started_frame: 0,
            is_faction_neutral: true,
            current_player_color: 0,
        }
    }
}

/// `setNextCreationFrame`: a logic random delay from now.
fn set_next_creation_frame(
    state: &mut OclUpdate,
    data: &OclUpdateModuleData,
    ctx: &mut NewObjectContext<'_>,
) {
    let delay = ctx
        .random
        .inclusive_i32(data.min_delay as i32, data.max_delay as i32) as u32;
    state.timer_started_frame = ctx.frame;
    state.next_creation_frame = ctx.frame.wrapping_add(delay);
}

/// `OCLUpdate::update`, every frame. A disabled object pushes the next
/// creation back a frame. A faction triggered one waits while no
/// playable side controls the object, starting the timer again on
/// capture or when the controlling player's color changes. Once the
/// creation frame has come and the object is built, the first time only
/// starts the timer; later, the timer starts again and the list (the
/// faction's, if faction triggered) is run where it stands, toward itself,
/// at its orientation, or at the nearest point of the map's edge.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &OclUpdateModuleData,
) -> io::Result<u32> {
    let disabled = list.objects[object].disabled_mask != 0;
    let building = list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0;
    let player = controlling_player(list, ctx, object);
    let ModuleState::Ocl(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an OCLUpdate module");
    };
    if disabled {
        state.next_creation_frame = state.next_creation_frame.wrapping_add(1);
        return Ok(UPDATE_SLEEP_NONE);
    }
    if data.is_faction_triggered {
        let player = &ctx.players.players[player];
        let playable = player
            .template
            .is_some_and(|t| ctx.player_templates.templates[t].playable_side);
        let color = player.color;
        if state.is_faction_neutral {
            if playable {
                state.current_player_color = color;
                state.is_faction_neutral = false;
                set_next_creation_frame(state, data, ctx);
            }
        } else if !playable {
            state.is_faction_neutral = true;
        } else if color != state.current_player_color {
            state.current_player_color = color;
            set_next_creation_frame(state, data, ctx);
        }
        if state.is_faction_neutral {
            return Ok(UPDATE_SLEEP_NONE);
        }
    }
    // shouldCreate.
    if ctx.frame < state.next_creation_frame || building {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if state.next_creation_frame == 0 {
        set_next_creation_frame(state, data, ctx);
        return Ok(UPDATE_SLEEP_NONE);
    }
    set_next_creation_frame(state, data, ctx);
    let o = &list.objects[object];
    let (pos, angle) = (o.position, o.orientation);
    let creation = if data.is_create_at_edge {
        find_closest_edge_point(list, ctx, pos)
    } else {
        pos
    };
    let ocl = if data.is_faction_triggered {
        let side = ctx.players.players[player]
            .template
            .map(|t| ctx.player_templates.templates[t].side.clone());
        let Some(side) = side else {
            return Ok(UPDATE_SLEEP_NONE);
        };
        let Some(info) = data.faction_ocl.iter().find(|i| i.faction_name == side) else {
            return Ok(UPDATE_SLEEP_NONE);
        };
        info.ocl
    } else {
        data.ocl
    };
    create_at(list, ctx, ocl, object, creation, Some(pos), Some(angle))?;
    Ok(UPDATE_SLEEP_NONE)
}

/// `TerrainLogic::findClosestEdgePoint`: on the extent's nearest side, the
/// first of equals in the order top, right, bottom and left, at the
/// ground's height.
pub(crate) fn find_closest_edge_point(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    closest_to: [f32; 3],
) -> [f32; 3] {
    let hi = crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
    let distances = [
        closest_to[1].abs(),
        (closest_to[0] - hi[0]).abs(),
        (closest_to[1] - hi[1]).abs(),
        closest_to[0].abs(),
    ];
    let mut best = 0;
    for side in 1..4 {
        if distances[side] < distances[best] {
            best = side;
        }
    }
    let mut point = closest_to;
    match best {
        0 => point[1] = 0.0,
        1 => point[0] = hi[0],
        2 => point[1] = hi[1],
        _ => point[0] = 0.0,
    }
    point[2] = ground_height(ctx.terrain, point[0], point[1]);
    point
}

/// `HUGE_DAMAGE_AMOUNT`.
const HUGE_DAMAGE_AMOUNT: f32 = 999_999.0;

/// What `createInternal` is called with: objects, with the primary's
/// transform, or a place, with no transform and perhaps an angle.
#[derive(Debug, Clone, Copy)]
enum Primary {
    Object,
    Place { pos: [f32; 3], angle: Option<f32> },
}

/// `ObjectCreationList::create` with a primary and perhaps a secondary
/// object, for its first object.
pub(crate) fn create(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    ocl: Option<NameKey>,
    primary: usize,
    secondary: Option<usize>,
    lifetime_frames: u32,
) -> io::Result<Option<usize>> {
    let secondary = secondary.map(|s| list.objects[s].position);
    create_internal(
        list,
        ctx,
        ocl,
        primary,
        Primary::Object,
        secondary,
        lifetime_frames,
    )
}

/// `ObjectCreationList::create` with a primary object for ownership, at a
/// place, with perhaps a secondary place and an angle.
pub(crate) fn create_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    ocl: Option<NameKey>,
    primary: usize,
    pos: [f32; 3],
    secondary: Option<[f32; 3]>,
    angle: Option<f32>,
) -> io::Result<Option<usize>> {
    let place = Primary::Place { pos, angle };
    create_internal(list, ctx, ocl, primary, place, secondary, 0)
}

/// `createInternal`: each nugget in turn. An `Attack`'s radius decal is the
/// client's, so it is not drawn.
fn create_internal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    ocl: Option<NameKey>,
    primary: usize,
    place: Primary,
    secondary: Option<[f32; 3]>,
    lifetime_frames: u32,
) -> io::Result<Option<usize>> {
    let Some(ocl) = ocl.and_then(|k| ctx.ocls.lists.get(&k)) else {
        return Ok(None);
    };
    let mut first = None;
    for nugget in &ocl.nuggets {
        let made = create_nugget(
            list,
            ctx,
            nugget,
            primary,
            place,
            secondary,
            lifetime_frames,
        )?;
        if first.is_none() {
            first = made;
        }
    }
    Ok(first)
}

/// `ObjectCreationNugget::create`'s location form with no angle
/// (`INVALID_ANGLE`), as the base `create(..., Bool createOwner, ...)`
/// forwards every nugget but a delivery (`ea-ObjectCreationList.cpp:122-125`).
pub(crate) fn create_nugget_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    nugget: &OclNugget,
    primary: usize,
    pos: [f32; 3],
    secondary: Option<[f32; 3]>,
) -> io::Result<Option<usize>> {
    let place = Primary::Place { pos, angle: None };
    create_nugget(list, ctx, nugget, primary, place, secondary, 0)
}

/// One nugget's `create`.
fn create_nugget(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    nugget: &OclNugget,
    primary: usize,
    place: Primary,
    secondary: Option<[f32; 3]>,
    lifetime_frames: u32,
) -> io::Result<Option<usize>> {
    Ok(match nugget {
        OclNugget::Create(nugget) => {
            create_generic(list, ctx, nugget, primary, place, lifetime_frames)?
        }
        OclNugget::ApplyRandomForce(nugget) => {
            if matches!(place, Primary::Object) {
                apply_random_force(list, ctx, nugget, primary);
            }
            None
        }
        OclNugget::FireWeapon(nugget) => {
            if let (Some(target), Some(key)) = (secondary, nugget.weapon) {
                let weapons = ctx.weapons;
                let template = weapons.get(key).expect("a weapon's template");
                crate::weapon::fire_temp_weapon_at_position(list, ctx, primary, template, target)?;
            }
            None
        }
        OclNugget::Attack(nugget) => {
            if let Some(target) = secondary {
                if let Some(module) = ai_module(list, primary) {
                    // `AttackNugget::create` locks the requested slot and
                    // attacks the secondary position. The original's
                    // constructor loaded the weapon set before any lock;
                    // this port loads it on first use.
                    crate::ai::attack::update_weapon_set(list, ctx, primary);
                    // `aiAttackPosition` has no failure path in the
                    // original; the port's unported continue-range and
                    // turret aim stops happen after the lock and part of
                    // the attack state are set. Keep the lazy weapon-set
                    // load (the original's constructor had already made
                    // it), but put the lock, current slot and AI state
                    // back so an unsupported attack leaves no command
                    // behind.
                    let before = list.objects[primary].clone();
                    crate::weapon::set_weapon_lock(
                        &mut list.objects[primary].weapon_set,
                        nugget.weapon_slot as usize,
                        crate::weapon::WeaponLock::Temporarily,
                    );
                    if let Err(error) = crate::ai::chase::ai_attack_position(
                        list,
                        ctx,
                        primary,
                        module,
                        target,
                        nugget.number_of_shots,
                        crate::module::CommandSource::Ai,
                    ) {
                        list.objects[primary] = before;
                        return Err(error);
                    }
                }
                attack_radius_decal(list, ctx, primary, nugget);
            }
            None
        }
        OclNugget::DeliverPayload(nugget) => {
            let primary_at = match place {
                Primary::Object => list.objects[primary].position,
                Primary::Place { pos, .. } => pos,
            };
            create_deliver_payload(list, ctx, nugget, primary, primary_at, secondary)?
        }
    })
}

/// The end of `AttackNugget::create`: the primary's first
/// `RadiusDecalUpdate` makes the nugget's delivery decal at the target
/// (`createRadiusDecal`), waking next frame if one was made (a texture
/// named and a positive radius; the drawing is the client's) and never
/// otherwise, and is told to drop it once the attack ends.
fn attack_radius_decal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    primary: usize,
    nugget: &iron_dunes_data::ocl::AttackNugget,
) {
    let o = &list.objects[primary];
    let behaviors = &ctx.things.templates[o.template].behavior_modules;
    let Some(module) = o.modules.iter().position(
        |m| matches!(m.kind, ModuleKind::Behavior(i) if behaviors[i].name == b"RadiusDecalUpdate"),
    ) else {
        return;
    };
    let made = !nugget.delivery_decal.name.is_empty() && nugget.delivery_decal_radius > 0.0;
    let delay = if made {
        UPDATE_SLEEP_NONE
    } else {
        crate::update::UPDATE_SLEEP_FOREVER
    };
    let phase = o.modules[module].update_phase(behaviors);
    let now = ctx.frame;
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef {
            object: primary,
            module,
        },
        now,
        delay,
        phase,
    );
    list.objects[primary].modules[module].state = ModuleState::RadiusDecal {
        kill_when_no_longer_attacking: true,
    };
}

/// `container->getContain()->isValidContainerFor(rider, true)` and
/// `container->getContain()->addToContain(rider)` for an object creation
/// list. A parachute keeps its own contain path; any other contain module
/// goes through the shared dispatch. `false` when the container has no
/// contain module, is already full, or forbids the rider, as the original's
/// debug crash then leaves it where it was made.
fn add_to_ocl_container(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<bool> {
    if let Some((module, data)) = crate::parachute::parachute_module(list, ctx, container) {
        if crate::parachute::is_valid_container_for(list, ctx, container, module, rider, data) {
            crate::parachute::add_to_contain(list, ctx, container, module, rider)?;
            return Ok(true);
        }
        return Ok(false);
    }
    if !crate::contain::has_contain(list, ctx, container) {
        return Ok(false);
    }
    if !crate::contain::is_valid_for_entering(list, ctx, container, rider, true)? {
        return Ok(false);
    }
    crate::contain::add_entering(list, ctx, container, rider)?;
    Ok(true)
}

/// `PartitionManager::tryPosition` as a spread formation's search asks it:
/// with `FPF_USE_HIGHEST_LAYER`, any height difference, no ignored or
/// relationship object and no source to path to. The highest layer's height
/// is used (a bridge's a little above), a cliff or water only refuses a
/// ground-layer point, and the small collision sphere is tested on that
/// layer.
fn try_formation_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    center: [f32; 3],
    dist: f32,
    angle: f32,
) -> io::Result<Option<[f32; 3]>> {
    let (x, y) = (
        // `Sin`/`Cos` leave the extended result on the x87 stack for the
        // multiply (`PartitionManager::tryPosition`, `0x51f035`-`0x51f05f`).
        x87_mul_ext(dist, x87_sin_cos_ext(angle).1) + center[0],
        x87_mul_ext(dist, x87_sin_cos_ext(angle).0) + center[1],
    );
    let mut pos = [x, y, 99999.0];
    let layer = highest_layer_for_destination(list, ctx, pos)?;
    pos[2] = layer_height(list, ctx, x, y, layer)?;
    // Slightly above the bridge, to account for fudge and sloppy art.
    if layer != LAYER_GROUND {
        pos[2] += 1.0;
    }
    if (pos[2] - center[2]).abs() > ANY_Z_DELTA {
        return Ok(None);
    }
    if layer == LAYER_GROUND && ctx.terrain.is_some_and(|t| t.is_cliff_cell(x, y)) {
        return Ok(None);
    }
    let cell_x = real_to_int_floor(x * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
    let cell_y = real_to_int_floor(y * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
    match list.pathfinder.cell_on(layer, cell_x, cell_y) {
        Some(cell) if cell.kind != CellType::Impassable => {}
        _ => return Ok(None),
    }
    if layer == LAYER_GROUND {
        if let Some(terrain) = ctx.terrain {
            if terrain.is_underwater(x, y)? {
                return Ok(None);
            }
        }
    }
    let geometry = GeometryInfo {
        geometry_type: GEOMETRY_NAMES
            .iter()
            .position(|&name| name == "SPHERE")
            .expect("a geometry type"),
        is_small: true,
        height: 5.0,
        major_radius: 5.0,
        minor_radius: 5.0,
    };
    if !potential_collisions(list, geometry, pos, angle, true)?.is_empty() {
        return Ok(None);
    }
    Ok(Some(pos))
}

/// `PartitionManager::findPositionAround` for a `SpreadFormation` nugget:
/// `FPF_USE_HIGHEST_LAYER`, from the drawn minimum radius to the maximum,
/// one point on the first ring, then each ring outward from the random
/// start angle to one side and the other until a spot is found. Off the
/// map, the center, as the original's scripted-setup shortcut.
fn find_formation_position(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: [f32; 3],
    min_radius: f32,
    max_radius: f32,
) -> io::Result<Option<[f32; 3]>> {
    /// `ringSpacing`.
    const RING_SPACING: f32 = 5.0;
    let hi = maximum_pathfind_extent(ctx);
    if !(0.0 < center[0] && center[0] < hi[0] && 0.0 < center[1] && center[1] < hi[1]) {
        return Ok(Some(center));
    }
    let start_angle = ctx.random.real_f32(0.0, TAU);
    let mut dist = min_radius;
    while dist <= max_radius {
        let angle_spacing = if dist == min_radius {
            TAU
        } else {
            (RING_SPACING / (dist + 1.0)) * (TAU / 6.0)
        };
        let samples = real_to_int_ceil((TAU / angle_spacing) / 2.0);
        for i in 0..samples {
            let turn = angle_spacing * i as f32;
            if let Some(pos) = try_formation_position(list, ctx, center, dist, start_angle + turn)?
            {
                return Ok(Some(pos));
            }
            if i != 0 {
                if let Some(pos) =
                    try_formation_position(list, ctx, center, dist, start_angle - turn)?
                {
                    return Ok(Some(pos));
                }
            }
        }
        dist += RING_SPACING;
    }
    Ok(None)
}

/// `DeliverPayloadNugget::create`: with no secondary position, it makes
/// nothing. Each aircraft of the formation, in its place (the first dead
/// on, the others off by the error radius), starts back along its line by
/// half again its delivery distance, on the primary's player's default
/// team, targetable by script, holding its payload, each in a container if
/// it has one. The first transport's die creator is the primary object, as
/// the original sets it; the others' is `INVALID_ID`, which notes nothing.
fn create_deliver_payload(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    nugget: &DeliverPayloadNugget,
    primary: usize,
    primary_at: [f32; 3],
    secondary: Option<[f32; 3]>,
) -> io::Result<Option<usize>> {
    let Some(secondary) = secondary else {
        return Ok(None);
    };
    let player = controlling_player(list, ctx, primary);
    let team = ctx.players.players[player].default_team;
    let (mut ccw, mut cw) = ([0.0_f32; 2], [0.0_f32; 2]);
    if nugget.formation_size > 1 {
        let mut dx = primary_at[0] - secondary[0];
        let mut dy = primary_at[1] - secondary[1];
        let length = (dx * dx + dy * dy).sqrt();
        dx /= length;
        dy /= length;
        let radians = 90.0_f32 * std::f32::consts::PI / 180.0;
        // The compiled code folds `dx*c + dy*-s + dx` into
        // `dx*(c + 1) - s*dy`, adding 1 to the extended cosine on the x87
        // stack; the sine is stored first (`0x60add7`-`0x60ae59`).
        let side = |radians: f32| {
            let s = iron_dunes_core::fast_math::x87_sin(radians);
            let (_, c) = x87_sin_cos_ext(radians);
            let c1 = c.add(iron_dunes_core::fast_math::X87Dd::ONE);
            let c1 = iron_dunes_core::fast_math::x87_round_to_f32(c1.hi, c1.lo);
            [dx * c1 - s * dy, dy * c1 + s * dx]
        };
        ccw = side(radians);
        cw = side(-radians);
    }
    let mut first_transport = None;
    for index in 0..nugget.formation_size {
        // An Int, truncated.
        let multiplier = (index.div_ceil(2) as f32 * nugget.formation_spacing) as i32 as f32;
        let side = if index % 2 == 1 { ccw } else { cw };
        let offset = [side[0] * multiplier, side[1] * multiplier];
        let mut start = primary_at;
        start[0] += offset[0];
        start[1] += offset[1];
        let mut move_to = secondary;
        move_to[0] += offset[0];
        move_to[1] += offset[1];
        let mut target = secondary;
        target[0] += offset[0] * (1.0 - nugget.convergence_factor);
        target[1] += offset[1] * (1.0 - nugget.convergence_factor);
        if nugget.error_radius > 1.0 && index > 0 {
            let radius = ctx.random.real_f32(0.0, nugget.error_radius);
            let angle = ctx.random.real_f32(0.0, TAU);
            let (s, c) = x87_sin_cos_ext(angle);
            target[0] += x87_mul_ext(radius, c);
            target[1] += x87_mul_ext(radius, s);
        }
        let orient =
            iron_dunes_core::fast_math::x87_atan2(move_to[1] - start[1], move_to[0] - start[0]);
        if nugget.data.dist_to_target > 0.0 {
            let (s, c) = x87_sin_cos_ext(orient);
            start[0] -= x87_mul_ext(nugget.data.dist_to_target, c) * 1.5;
            start[1] -= x87_mul_ext(nugget.data.dist_to_target, s) * 1.5;
        }
        let Some(template) = ctx.things.find_index(&nugget.transport_name) else {
            return Ok(None);
        };
        let transport = new_object(list, ctx, template, team, 0)?;
        first_transport.get_or_insert(transport);
        set_position(list, ctx, transport, start)?;
        set_orientation(list, ctx, transport, orient)?;
        list.objects[transport].producer = list.objects[primary].id;
        // Adding this flag allows enemy players to target it manually.
        crate::properties::set_script_status(
            list,
            transport,
            crate::properties::OBJECT_STATUS_SCRIPT_TARGETABLE,
            true,
            ctx,
        );
        if nugget.delay_delivery_frames_max > 0 {
            let delay = ctx
                .random
                .inclusive_i32(0, nugget.delay_delivery_frames_max as i32)
                as u32;
            let frame = ctx.frame.wrapping_add(delay);
            crate::properties::set_disabled_until(list, ctx, transport, DISABLED_DEFAULT, frame)?;
        }
        // Notify special power tracking: only the first formation member
        // gets the primary as its die creator; the rest get INVALID_ID.
        if let Some(die) = special_power_completion_die(list, ctx, transport) {
            let creator = if index == 0 {
                list.objects[primary].id
            } else {
                INVALID_ID
            };
            crate::death::set_special_power_completion_creator(list, transport, die, creator);
        }
        let Some(ai) = ai_module(list, transport) else {
            continue;
        };
        if !matches!(
            module_data(list, ctx, transport, ai),
            Some(ModuleData::DeliverPayloadAiUpdate(_))
        ) {
            continue;
        }
        if nugget.start_at_max_speed {
            if let Some(physics) = physics_module(list, ctx, transport) {
                let dir = crate::physics::unit_direction_2d(&list.objects[transport]);
                let state = crate::ai::ai(list, transport, ai);
                let speed = state.current_locomotor.map_or(0.0, |c| {
                    crate::ai::locomotion::max_speed(
                        ctx,
                        &state.locomotor_set.locomotors[c],
                        crate::body::damage_state(list, transport),
                    )
                });
                // `physics->getMass()`, with the transport's contents.
                let factor = speed * crate::physics::get_mass(list, ctx, transport);
                crate::ai::apply_motive_force(
                    list,
                    ctx,
                    transport,
                    physics,
                    [dir[0] * factor, dir[1] * factor, 0.0],
                );
            }
        }
        crate::ai::deliver::deliver_payload(
            list,
            ctx,
            transport,
            ai,
            move_to,
            target,
            &nugget.data,
        )?;
        if nugget.start_at_preferred_height {
            let state = crate::ai::ai(list, transport, ai);
            let preferred = state
                .current_locomotor
                .map_or(0.0, |c| state.locomotor_set.locomotors[c].preferred_height);
            start[2] = ground_height(ctx.terrain, start[0], start[1]) + preferred;
            set_position(list, ctx, transport, start)?;
        }
        let container = (!nugget.put_in_container_name.is_empty())
            .then(|| ctx.things.find_index(&nugget.put_in_container_name))
            .flatten();
        for payload in &nugget.payload {
            let Some(template) = ctx.things.find_index(&payload.name) else {
                return Ok(None);
            };
            for payload_index in 0..payload.count {
                let mut made = new_object(list, ctx, template, team, 0)?;
                set_position(list, ctx, made, start)?;
                list.objects[made].producer = list.objects[transport].id;
                // Notify special power tracking: only the first payload of
                // the first formation member gets the primary as its die
                // creator; the others get INVALID_ID.
                if let Some(die) = special_power_completion_die(list, ctx, made) {
                    let creator = if index == 0 && payload_index == 0 {
                        list.objects[primary].id
                    } else {
                        INVALID_ID
                    };
                    crate::death::set_special_power_completion_creator(list, made, die, creator);
                }
                if let Some(container) = container {
                    let wrapped = new_object(list, ctx, container, team, 0)?;
                    set_position(list, ctx, wrapped, start)?;
                    list.objects[wrapped].producer = list.objects[transport].id;
                    if let Some(die) = special_power_completion_die(list, ctx, wrapped) {
                        let creator = if index == 0 && payload_index == 0 {
                            list.objects[primary].id
                        } else {
                            INVALID_ID
                        };
                        crate::death::set_special_power_completion_creator(
                            list, wrapped, die, creator,
                        );
                    }
                    if add_to_ocl_container(list, ctx, wrapped, made)? {
                        made = wrapped;
                    }
                }
                crate::contain::add_to_transport(list, ctx, transport, made)?;
            }
        }
    }
    Ok(first_transport)
}

/// The module `findSpecialPowerCompletionDie` finds, if any.
fn special_power_completion_die(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::SpecialPowerCompletionDie(_))
        )
    })
}

/// `calcRandomForce`. `inlined` is its copy in
/// `ApplyRandomForceNugget::create`, compiled with a rounded `Rotate_Y`
/// sine (see [`crate::physics::random_force_vector_inlined`]); the generic
/// nugget calls the out-of-line rotations.
fn calc_random_force(
    ctx: &mut NewObjectContext<'_>,
    min_mag: f32,
    max_mag: f32,
    min_pitch: f32,
    max_pitch: f32,
    inlined: bool,
) -> [f32; 3] {
    let angle = ctx.random.real_f32(0.0, TAU);
    let pitch = ctx.random.real_f32(min_pitch, max_pitch);
    let mag = ctx.random.real_f32(min_mag, max_mag);
    if inlined {
        crate::physics::random_force_vector_inlined(angle, pitch, mag)
    } else {
        crate::physics::random_force_vector(angle, pitch, mag)
    }
}

/// `ApplyRandomForceNugget::create`: a force and a random spin.
fn apply_random_force(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    nugget: &ApplyRandomForceNugget,
    primary: usize,
) {
    let Some(p) = physics_module(list, ctx, primary) else {
        return;
    };
    let (min, max) = (nugget.min_mag, nugget.max_mag);
    let force = calc_random_force(ctx, min, max, nugget.min_pitch, nugget.max_pitch, true);
    apply_force(list, ctx, primary, p, force);
    let spin = nugget.spin_rate;
    let yaw = ctx.random.real_f32(-spin, spin);
    let roll = ctx.random.real_f32(-spin, spin);
    let pitch = ctx.random.real_f32(-spin, spin);
    set_pitch_yaw_roll_rates(list, primary, p, [pitch, yaw, roll]);
}

fn physics_mut(list: &mut ObjectList, object: usize, p: usize) -> &mut Physics {
    let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state else {
        unreachable!("a physics module");
    };
    physics
}

/// `GenericObjectCreationNugget::create`: from an object, not if it should
/// skip one significantly airborne; from a place, an unset angle being 0.
fn create_generic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    nugget: &GenericNugget,
    primary: usize,
    place: Primary,
    lifetime_frames: u32,
) -> io::Result<Option<usize>> {
    match place {
        Primary::Object => {
            if nugget.skip_if_significantly_airborne
                && crate::ai::chase::is_significantly_above_terrain(list, ctx, primary)
            {
                return Ok(None);
            }
            let mtx = crate::art::object_transform(list, primary);
            let (pos, orientation) = (
                list.objects[primary].position,
                list.objects[primary].orientation,
            );
            really_create(
                list,
                ctx,
                nugget,
                pos,
                Some(&mtx),
                orientation,
                primary,
                lifetime_frames,
            )
        }
        Primary::Place { pos, angle } => really_create(
            list,
            ctx,
            nugget,
            pos,
            None,
            angle.unwrap_or(0.0),
            primary,
            lifetime_frames,
        ),
    }
}

/// `reallyCreate`: on the source's controlling player's default team, its
/// layer kept, one of the names picked for each to make. Skipping debris is
/// the game's dynamic detail, off at any frame rate its masks do not change
/// for; `GenericDebris` stands for a model, which is the drawable's. A
/// `PutInContainer` container is made first and receives what it can hold
/// (a parachute through its own path, any other through the shared contain
/// dispatch). A `SpreadFormation` places each made object on a random spot
/// around the creation point, from the nugget's minimum to its maximum
/// distance, on the highest layer there. The fades are the drawable's.
#[allow(clippy::too_many_arguments)]
fn really_create(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    nugget: &GenericNugget,
    pos: [f32; 3],
    mtx: Option<&Matrix3D>,
    orientation: f32,
    source: usize,
    lifetime_frames: u32,
) -> io::Result<Option<usize>> {
    if nugget.names.is_empty() {
        return Ok(None);
    }
    let player = controlling_player(list, ctx, source);
    if nugget.requires_live_player && ctx.players.players[player].is_player_dead {
        return Ok(None);
    }
    let team = ctx.players.players[player].default_team;
    let debris = ctx.things.find_index(b"GenericDebris");
    let source_id = list.objects[source].id;
    let source_layer = list.objects[source].layer;
    // `reallyCreate`'s container is made before what it holds, gets the
    // nugget's own properties after it, and is the list's first object.
    let mut container = None;
    if !nugget.put_in_container.is_empty() {
        if let Some(template) = ctx.things.find_index(&nugget.put_in_container) {
            let made = new_object(list, ctx, template, team, 0)?;
            list.objects[made].producer = source_id;
            container = Some(made);
        }
    }
    let mut first = container;
    for _ in 0..nugget.debris_to_generate {
        let pick = ctx.random.inclusive_i32(0, nugget.names.len() as i32 - 1) as usize;
        let template = if nugget.names_are_objects {
            ctx.things.find_index(&nugget.names[pick])
        } else {
            debris
        };
        let Some(template) = template else {
            continue;
        };
        let made = new_object(list, ctx, template, team, 0)?;
        first = first.or(Some(made));
        list.objects[made].producer = source_id;
        if !nugget.names_are_objects {
            list.objects[made].debris = Some(Box::new(crate::object::DebrisArt {
                model: nugget.names[pick].clone(),
                house_colored: nugget.ok_to_change_model_color,
                shadow_type: nugget.shadow_type,
                anims: None,
                fx_final: nugget.fx_final,
            }));
        }
        if nugget.preserve_layer && container.is_none() && source_layer != LAYER_GROUND {
            list.objects[made].layer = source_layer;
        }
        if let Some(container) = container {
            add_to_ocl_container(list, ctx, container, made)?;
        }
        let created_at = if nugget.spread_formation {
            let min_radius = ctx.random.real_f32(
                nugget.min_distance_a_formation,
                nugget.min_distance_b_formation,
            );
            find_formation_position(list, ctx, pos, min_radius, nugget.max_distance_formation)?
                .unwrap_or(pos)
        } else {
            pos
        };
        do_stuff_to_obj(
            list,
            ctx,
            nugget,
            made,
            created_at,
            mtx,
            orientation,
            source,
            lifetime_frames,
        )?;
    }
    if let Some(container) = container {
        do_stuff_to_obj(
            list,
            ctx,
            nugget,
            container,
            pos,
            mtx,
            orientation,
            source,
            lifetime_frames,
        )?;
    }
    Ok(first)
}

/// `doStuffToObj`, as the logic sees it. The created object's drawable
/// being hidden along with a hidden source's is the client's.
#[allow(clippy::too_many_arguments)]
fn do_stuff_to_obj(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    nugget: &GenericNugget,
    object: usize,
    pos: [f32; 3],
    mtx: Option<&Matrix3D>,
    mut orientation: f32,
    source: usize,
    lifetime_frames: u32,
) -> io::Result<()> {
    let disposition = |bits: u32| nugget.disposition & bits != 0;
    set_lifetime(list, ctx, object, nugget, lifetime_frames);
    if !nugget.names_are_objects && !nugget.anim_sets.is_empty() {
        let thing = &ctx.things.templates[list.objects[object].template];
        let draws = thing
            .draw_modules
            .iter()
            .filter(|d| d.name == b"W3DDebrisDraw")
            .count();
        for _ in 0..draws {
            let which =
                ctx.random
                    .inclusive_i32(0, nugget.anim_sets.len() as i32 - 1) as usize;
            if let Some(debris) = list.objects[object].debris.as_mut() {
                let set = &nugget.anim_sets[which];
                debris.anims = Some([set.initial.clone(), set.flying.clone(), set.final_.clone()]);
            }
        }
    }
    let mut offset = [nugget.offset.x, nugget.offset.y, nugget.offset.z];
    // `adjustVector`: the out-of-line `Matrix3D::Rotate_Vector`.
    if let Some(m) = mtx {
        offset = m.rotate_vector(offset);
    }
    let mut chunk_pos = [pos[0] + offset[0], pos[1] + offset[1], pos[2] + offset[2]];
    if !nugget.particle_sys_name.is_empty() {
        // The client's: a recorded call, nothing the logic reads.
        list.fx_events
            .push(crate::fx_events::FxEvent::OclParticles {
                object: list.objects[object].id,
                system: nugget.particle_sys_name.clone(),
            });
    }
    let physics = physics_module(list, ctx, object);
    if nugget.ignore_primary_obstacle {
        if let Some(p) = physics {
            physics_mut(list, object, p).ignore_collisions_with = list.objects[source].id;
        }
    }
    let health_percent = ctx.random.real_f32(nugget.min_health, nugget.max_health);
    let thing = &ctx.things.templates[list.objects[object].template];
    let percent = (health_percent * 100.0) as i32;
    let rubble =
        crate::body::set_initial_health(&mut list.objects[object], thing, &ctx.body, percent);
    crate::body::reclassify_rubble(list, ctx, object, rubble)?;
    crate::spawn::enslave(list, ctx, object, source)?;
    let thing = &ctx.things.templates[list.objects[object].template];
    if nugget.inherits_veterancy && thing.is_trainable {
        // EA's `setVeterancyLevel(v)` asks for feedback, but the retail
        // oracle requests no `UnitPromoted` for the new object (the
        // community build passes FALSE too).
        let level = list.objects[source].veterancy_level;
        crate::object::set_veterancy_level_quietly(list, object, level, ctx)?;
    }
    if nugget.invulnerable_time > 0 {
        // `Object::goInvulnerable`: the same private defector status and
        // absolute helper timer `Object::defect` uses, without a team
        // change. It runs here, after the veterancy transfer and before the
        // dispositions, as `doStuffToObj` does.
        crate::capture::go_invulnerable(list, object, ctx.frame, nugget.invulnerable_time);
    }
    if disposition(INHERIT_VELOCITY) {
        if let (Some(q), Some(p)) = (physics_module(list, ctx, source), physics) {
            let vel = physics_mut(list, source, q).vel;
            apply_force(list, ctx, object, p, vel);
        }
    }
    if disposition(LIKE_EXISTING) {
        match mtx {
            Some(m) => set_transform_matrix(list, ctx, object, m)?,
            None => set_orientation(list, ctx, object, orientation)?,
        }
        set_position(list, ctx, object, chunk_pos)?;
        let [x, y, z] = list.objects[source].position;
        if z - ground_height(ctx.terrain, x, y) > 0.0 {
            if let Some(p) = physics {
                physics_mut(list, object, p).flags |= ALLOW_TO_FALL;
            }
        }
        let thing = &ctx.things.templates[list.objects[object].template];
        if is_kind_of(thing, "STRUCTURE") {
            // `TerrainLogic::flattenTerrain(obj)`: the object has just
            // been placed, so its footprint is at the created position.
            if let Some(terrain) = ctx.terrain {
                terrain.flatten_terrain(
                    &list.objects[object].geometry,
                    list.objects[object].position,
                    list.objects[object].orientation,
                )?;
            }
            // The original reads the creation point, not the object's
            // offset position, for the height above the flattened ground.
            let adjusted = [
                list.objects[object].position[0],
                list.objects[object].position[1],
                ground_height(ctx.terrain, pos[0], pos[1]),
            ];
            set_position(list, ctx, object, adjusted)?;
            // After flattening, as the original notes: the footprint uses
            // the lowered height.
            add_object_to_pathfind_map(list, ctx, object);
        }
    }
    if disposition(ON_GROUND_ALIGNED) {
        chunk_pos[2] = 99999.0;
        let layer = highest_layer_for_destination(list, ctx, chunk_pos)?;
        let angle = ctx.random.real_f32(0.0, TAU);
        set_orientation(list, ctx, object, angle)?;
        chunk_pos[2] = layer_height(list, ctx, chunk_pos[0], chunk_pos[1], layer)?;
        // Slightly above the bridge, to account for fudge and sloppy art.
        if layer != LAYER_GROUND {
            chunk_pos[2] += 1.0;
        }
        list.objects[object].layer = layer;
        set_position(list, ctx, object, chunk_pos)?;
    }
    if disposition(SEND_IT_OUT) {
        let angle = ctx.random.real_f32(0.0, TAU);
        set_orientation(list, ctx, object, angle)?;
        chunk_pos[2] = ground_height(ctx.terrain, chunk_pos[0], chunk_pos[1]);
        set_position(list, ctx, object, chunk_pos)?;
        if let Some(p) = physics {
            let state = physics_mut(list, object, p);
            if !nugget.names_are_objects {
                state.mass = nugget.mass;
            }
            state.extra_friction = nugget.extra_friction;
            let horiz = 4.0 * nugget.disposition_intensity;
            let force = [
                ctx.random.real_f32(-horiz, horiz),
                ctx.random.real_f32(-horiz, horiz),
                0.0,
            ];
            apply_force(list, ctx, object, p, force);
            if nugget.orient_in_force_direction {
                orientation = iron_dunes_core::fast_math::x87_atan2(force[1], force[0]);
            }
        }
    }
    if disposition(SEND_IT_FLYING | SEND_IT_UP | RANDOM_FORCE) {
        if let Some(m) = mtx {
            set_transform_matrix(list, ctx, object, m)?;
        }
        set_position(list, ctx, object, chunk_pos)?;
        if let Some(p) = physics {
            let state = physics_mut(list, object, p);
            if !nugget.names_are_objects {
                state.mass = nugget.mass;
            }
            state.extra_bounciness = nugget.extra_bounciness;
            state.extra_friction = nugget.extra_friction;
            state.flags |= ALLOW_BOUNCE;
            // `setBounceSound`: the physics' `m_bounceSound`, which is not
            // saved and only the client plays.
            if !nugget.bounce_sound.is_empty() {
                let id = list.objects[object].id;
                list.fx_events.push(crate::fx_events::FxEvent::BounceSound {
                    object: id,
                    event: nugget.bounce_sound.clone(),
                });
            }
            // If omitted from the INI, based on the intensity.
            let spin = if nugget.spin_rate >= 0.0 {
                nugget.spin_rate
            } else {
                (PI / 32.0) * nugget.disposition_intensity
            };
            let rate = |r: f32| if r >= 0.0 { r } else { spin };
            let (yaw_rate, roll_rate, pitch_rate) = (
                rate(nugget.yaw_rate),
                rate(nugget.roll_rate),
                rate(nugget.pitch_rate),
            );
            let yaw = ctx.random.real_f32(-yaw_rate, yaw_rate);
            let roll = ctx.random.real_f32(-roll_rate, roll_rate);
            let pitch = ctx.random.real_f32(-pitch_rate, pitch_rate);
            let intensity = nugget.disposition_intensity;
            let force = if disposition(SEND_IT_FLYING) {
                let (horiz, vert) = (4.0 * intensity, 3.0 * intensity);
                [
                    ctx.random.real_f32(-horiz, horiz),
                    ctx.random.real_f32(-horiz, horiz),
                    ctx.random.real_f32(vert * 0.33, vert),
                ]
            } else if disposition(SEND_IT_UP) {
                let (horiz, vert) = (2.0 * intensity, 4.0 * intensity);
                [
                    ctx.random.real_f32(-horiz, horiz),
                    ctx.random.real_f32(-horiz, horiz),
                    ctx.random.real_f32(vert * 0.75, vert),
                ]
            } else {
                calc_random_force(
                    ctx,
                    nugget.min_mag,
                    nugget.max_mag,
                    nugget.min_pitch,
                    nugget.max_pitch,
                    false,
                )
            };
            apply_force(list, ctx, object, p, force);
            if nugget.orient_in_force_direction {
                orientation = iron_dunes_core::fast_math::x87_atan2(force[1], force[0]);
            }
            // PhysicsBehavior::setAngles( orientation, 0, 0 ).
            let mut m = Matrix3D::IDENTITY;
            m.translate(list.objects[object].position);
            m.pre_rotate_x(-0.0);
            m.pre_rotate_y(0.0);
            m.pre_rotate_z(orientation);
            set_transform_matrix(list, ctx, object, &m)?;
            set_pitch_yaw_roll_rates(list, object, p, [pitch, yaw, roll]);
        }
    }
    if disposition(WHIRLING) {
        if let Some(p) = physics {
            let intensity = nugget.disposition_intensity;
            let yaw = ctx.random.real_f32(-intensity, intensity);
            let roll = ctx.random.real_f32(-intensity, intensity);
            let pitch = ctx.random.real_f32(-intensity, intensity);
            set_pitch_yaw_roll_rates(list, object, p, [pitch, yaw, roll]);
        }
    }
    if disposition(FLOATING) {
        // ObjectCreationList.cpp: `findUpdateModule("FloatUpdate")` then
        // `setEnabled(TRUE)`. A module already enabled by its data is
        // unchanged; enabling a disabled one needs per-object runtime
        // state, which `ModuleState` does not have yet, so that case
        // still stops. No stock list reaches it: every `FLOATING`
        // nugget is a `CreateDebris` for `GenericDebris`, which names no
        // `FloatUpdate`.
        let nuggets = &ctx.things.templates[list.objects[object].template].behavior_modules;
        let found = list.objects[object]
            .modules
            .iter()
            .position(|module| match module.kind {
                ModuleKind::Behavior(i) => nuggets[i].name == b"FloatUpdate",
                ModuleKind::Helper(_) => false,
            });
        if found.is_some_and(|module| {
            matches!(
                module_data(list, ctx, object, module),
                Some(ModuleData::FloatUpdate(d)) if !d.enabled
            )
        }) {
            return Err(unsupported(
                "enabling a disabled float update from an object creation list is not ported: FloatUpdate has no runtime enabled state",
            ));
        }
    }
    if nugget.contain_inside_source_object {
        // The object has been totally made, so stuff it inside the source
        // if it has a contain module that accepts it. A failure stillborns
        // it, as the original's debug assert then destroy does; the
        // source's hidden drawable hiding the created one is the client's.
        if !add_to_ocl_container(list, ctx, source, object)? {
            crate::destroy::destroy_object(list, ctx, object)?;
        }
    }
    if nugget.dies_on_bad_land {
        die_on_bad_land(list, ctx, object)?;
    }
    Ok(())
}

/// The `LifetimeUpdate`'s `setLifetimeRange` of a made object: a lifetime
/// passed in overrides any, and one from the list overrides the object's.
fn set_lifetime(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    nugget: &GenericNugget,
    lifetime_frames: u32,
) {
    let range = if lifetime_frames != 0 {
        (lifetime_frames, lifetime_frames)
    } else if nugget.max_frames > 0 {
        (nugget.min_frames, nugget.max_frames)
    } else {
        return;
    };
    let o = &list.objects[object];
    let Some(module) = o
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Lifetime { .. }))
    else {
        return;
    };
    let delay = (ctx.random.inclusive_i32(range.0 as i32, range.1 as i32) as u32).max(1);
    let now = ctx.frame;
    list.objects[object].modules[module].state = ModuleState::Lifetime {
        die_frame: now.wrapping_add(delay),
    };
    let o = &list.objects[object];
    let phase = o.modules[module].update_phase(&ctx.things.templates[o.template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        now,
        delay,
        phase,
    );
}

/// The end of `doStuffToObj`: landing in water floods it; off the map or
/// on a cell of cliff, water or the impassable, it is killed. The cell is
/// the object's layer's, which is the ground's where the layer has none.
fn die_on_bad_land(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let [x, y, z] = list.objects[object].position;
    let water = match ctx.terrain {
        Some(terrain) if terrain.is_underwater(x, y)? => terrain.water_height(x, y)?,
        _ => None,
    };
    if water.is_some_and(|w| z <= w + 10.0) && list.objects[object].layer == LAYER_GROUND {
        let name = |names: &[&str], wanted: &str| {
            names
                .iter()
                .position(|&n| n == wanted)
                .expect("a known name")
        };
        let info = DamageInfo {
            damage_type: name(&DAMAGE_TYPE_NAMES, "WATER"),
            death_type: name(&DEATH_NAMES, "FLOODED"),
            kill: false,
            source: None,
            amount: HUGE_DAMAGE_AMOUNT,
            status_type: 0,
        };
        crate::body::attempt_damage(list, ctx, object, &info)?;
    }
    let layer = list.objects[object].layer;
    let cell = list.pathfinder.cell_on(
        layer,
        real_to_int(x * crate::pathfind::INV_PATHFIND_CELL_SIZE_F),
        real_to_int(y * crate::pathfind::INV_PATHFIND_CELL_SIZE_F),
    );
    let bad = cell.is_none_or(|cell| {
        matches!(
            cell.kind,
            CellType::Cliff | CellType::Water | CellType::Impassable
        )
    });
    if list.objects[object].off_map || bad {
        crate::death::kill(list, ctx, object)?;
    }
    Ok(())
}
