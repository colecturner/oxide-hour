// Based on EA's WaveGuideUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `WaveGuideUpdate`: the moving wall of water a dam's death sends along the
//! `WaveGuide1` waypoint path. It disables itself the first time it updates,
//! waits for a script to re-enable it, then follows the path, shapes a
//! front of splash points across its width, floods and damages what it
//! passes over, and destroys itself when it reaches the path's end.
//!
//! The grid water's vertex heights the front raises are kept in the
//! logic, because `TerrainLogic::isUnderwater` reads them; the mesh
//! rendering, the spray and shore particles, the sounds, the radar refresh
//! and the drawable's flooded condition are the client's and are not
//! modelled. The logic random draw for the random splash sound is kept,
//! because it consumes the shared stream.

use crate::art::object_transform;
use crate::body::DamageInfo;
use crate::game_logic::is_kind_of;
use crate::module::{CommandSource, ModuleState};
use crate::object::{NewObjectContext, ObjectList};
use crate::update::UPDATE_SLEEP_NONE;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::WaveGuideUpdateModuleData;
use std::io;

/// `MAX_WAVEGUIDE_SHAPE_POINTS`.
const MAX_WAVEGUIDE_SHAPE_POINTS: usize = 64;

/// `DISABLED_DEFAULT`.
const DISABLED_DEFAULT: usize = 0;

/// `PATH_EXTRA_DISTANCE` (`10 * PATHFIND_CELL_SIZE_F`).
const PATH_EXTRA_DISTANCE: f32 = 100.0;

/// `LOGICFRAMES_PER_SECOND / 2.0f`: the splash sound is tried this often.
const SPLASH_SOUND_INTERVAL: f32 = 15.0;

/// `WaveGuideUpdate`'s state.
#[derive(Debug, Clone, PartialEq)]
pub struct WaveGuide {
    /// `m_needDisable`: the first update disables the object, as its
    /// constructor cannot.
    pub need_disable: bool,
    /// `m_activeFrame`.
    pub active_frame: u32,
    /// `m_initialized`.
    pub initialized: bool,
    /// `m_shapePoints`: the front in local object space.
    pub shape_points: [[f32; 3]; MAX_WAVEGUIDE_SHAPE_POINTS],
    /// `m_transformedShapePoints`: the front in world space, with each
    /// point's z replaced by the ground height there.
    pub transformed_shape_points: [[f32; 3]; MAX_WAVEGUIDE_SHAPE_POINTS],
    /// `m_shapePointCount`.
    pub shape_point_count: usize,
    /// `m_splashSoundFrame`.
    pub splash_sound_frame: u32,
    /// `m_finalDestination`.
    pub final_destination: [f32; 3],
}

impl Default for WaveGuide {
    fn default() -> Self {
        Self {
            need_disable: true,
            active_frame: 0,
            initialized: false,
            shape_points: [[0.0; 3]; MAX_WAVEGUIDE_SHAPE_POINTS],
            transformed_shape_points: [[0.0; 3]; MAX_WAVEGUIDE_SHAPE_POINTS],
            shape_point_count: 0,
            splash_sound_frame: 0,
            final_destination: [0.0; 3],
        }
    }
}

fn state(list: &ObjectList, object: usize, module: usize) -> &WaveGuide {
    match &list.objects[object].modules[module].state {
        ModuleState::WaveGuide(w) => w,
        _ => unreachable!("a WaveGuideUpdate module"),
    }
}

fn state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut WaveGuide {
    match &mut list.objects[object].modules[module].state {
        ModuleState::WaveGuide(w) => w,
        _ => unreachable!("a WaveGuideUpdate module"),
    }
}

/// `WaveGuideUpdate::computeWaveShapePoints`: `halfY` truncates the real
/// half-size to an `Int`; each step adds the (real) spacing to the `Int`
/// `y`, which C++ truncates back toward zero. The parabola's x is
/// `-(y * y) / bend` in whole y, zero without a bend.
fn compute_wave_shape_points(wave: &mut WaveGuide, data: &WaveGuideUpdateModuleData) {
    let half_y = (data.y_size / 2.0) as i32;
    let mut y = -half_y;
    while y < half_y {
        if wave.shape_point_count >= MAX_WAVEGUIDE_SHAPE_POINTS {
            break;
        }
        let x = if data.wave_bend_magnitude != 0.0 {
            -((y * y) as f32) / data.wave_bend_magnitude
        } else {
            0.0
        };
        wave.shape_points[wave.shape_point_count] = [x, y as f32, 0.0];
        wave.shape_point_count += 1;
        // C++'s `y += m_linearWaveSpacing`, an `Int` assigned a `Real`.
        y = (y as f32 + data.linear_wave_spacing) as i32;
    }
}

/// `WaveGuideUpdate::startMoving`: play the looping sound (the client's),
/// then walk the `WaveGuide1` path. A node with more than one link fails,
/// a last node with no link fails, and the final destination is the last
/// node visited. The object faces the first link; with an AI module it
/// jumps to the first waypoint on the ground and follows the path with
/// the extra distance that keeps it from slowing at each node.
fn start_moving(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    // `TheAudio->addAudioEvent( loopingSound )` is the client's.
    let Some(terrain) = ctx.terrain else {
        return Ok(true);
    };
    let ways = terrain.waypoints;
    let Some(waypoint) = ways.iter().position(|w| w.name == b"WaveGuide1") else {
        return Ok(true);
    };
    let mut destination = [0.0f32; 3];
    let mut verify = Some(waypoint);
    while let Some(i) = verify {
        if ways[i].links.len() > 1 {
            return Ok(false);
        }
        destination = ways[i].location;
        verify = ways[i].links.first().copied();
    }
    state_mut(list, object, module).final_destination = destination;
    let Some(next) = ways[waypoint].links.first().copied() else {
        return Ok(false);
    };
    let v = [
        ways[next].location[0] - ways[waypoint].location[0],
        ways[next].location[1] - ways[waypoint].location[1],
    ];
    let angle = crate::terrain::to_angle(v);
    crate::object::set_orientation(list, ctx, object, angle)?;
    let ai_module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)));
    if let Some(ai_module) = ai_module {
        let [x, y, _] = ways[waypoint].location;
        let z = crate::terrain::ground_height(ctx.terrain, x, y);
        crate::object::set_position(list, ctx, object, [x, y, z])?;
        crate::ai::moving::ai_follow_waypoint_path(
            list,
            ctx,
            object,
            ai_module,
            waypoint,
            CommandSource::Ai,
        )?;
        crate::ai::ai_mut(list, object, ai_module).path_extra_distance = PATH_EXTRA_DISTANCE;
    }
    Ok(true)
}

/// `WaveGuideUpdate::initWaveGuide`: start moving and compute the front.
/// The spray particle systems it would attach are the client's.
fn init_wave_guide(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &WaveGuideUpdateModuleData,
) -> io::Result<bool> {
    if !start_moving(list, ctx, object, module)? {
        return Ok(false);
    }
    compute_wave_shape_points(state_mut(list, object, module), data);
    Ok(true)
}

/// `WaveGuideUpdate::transformWaveShape`: every local point through the
/// object's transform, with its z replaced by the terrain height there.
fn transform_wave_shape(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let transform = object_transform(list, object);
    let count = state(list, object, module).shape_point_count;
    let points = state(list, object, module).shape_points;
    let wave = state_mut(list, object, module);
    for (i, local) in points.iter().enumerate().take(count) {
        let mut point = transform.transform_vector(*local);
        point[2] = crate::terrain::ground_height(ctx.terrain, point[0], point[1]);
        wave.transformed_shape_points[i] = point;
    }
}

/// `WaveGuideUpdate::doWaterMotion`: each front sample pushes the client
/// water grid's vertices near it up to the preferred height. The same
/// heights are what `TerrainLogic::isUnderwater` reads for grid water, so
/// the logic keeps them ([`crate::terrain::Terrain::add_water_velocity`]).
fn do_water_motion(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &WaveGuideUpdateModuleData,
) {
    let Some(terrain) = ctx.terrain else {
        return;
    };
    let count = state(list, object, module).shape_point_count;
    let points = state(list, object, module).transformed_shape_points;
    for point in points.into_iter().take(count) {
        terrain.add_water_velocity(
            point[0],
            point[1],
            data.water_velocity,
            data.preferred_height,
        );
    }
}

/// `WaveGuideUpdate::doDamage`: for each front sample, everything within
/// the damage radius that is not a waveguide or a bridge tower and is at
/// or below the preferred height (bridges are exempt). A point behind the
/// wave, by the retail dot product against the absolute world point rather
/// than a forward vector, is flooded once: wet, toppled, water damage, and
/// a bridge replaced with the `WaterWaveBridge` wreck and removed from the
/// terrain logic.
fn do_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &WaveGuideUpdateModuleData,
) -> io::Result<()> {
    let count = state(list, object, module).shape_point_count;
    let points = state(list, object, module).transformed_shape_points;
    for point in points.into_iter().take(count) {
        let objects = crate::partition::objects_in_range_of_position(
            list,
            point,
            data.damage_radius,
            |_| Ok(true),
        )?;
        for other in objects {
            if !list.is_live(other) {
                continue;
            }
            let thing = &ctx.things.templates[list.objects[other].template];
            if is_kind_of(thing, "WAVEGUIDE") || is_kind_of(thing, "BRIDGE_TOWER") {
                continue;
            }
            let obj_pos = list.objects[other].position;
            let bridge = is_kind_of(thing, "BRIDGE");
            if obj_pos[2] > data.preferred_height && !bridge {
                continue;
            }
            let v = crate::terrain::normalize([obj_pos[0] - point[0], obj_pos[1] - point[1], 0.0]);
            // Retail bug preserved: the dot product is against the absolute
            // transformed shape point, not the wave's forward vector.
            let angle = v[0] * point[0] + v[1] * point[1] + v[2] * point[2];
            if angle >= 0.0 {
                continue;
            }
            let wet = crate::death::status_bit("WET");
            if list.objects[other].status & wet != 0 {
                continue;
            }
            // `WaveHit01` is the client's.
            crate::properties::set_object_status(list, ctx, other, wet, true)?;
            let topple_vector = [obj_pos[0] - point[0], obj_pos[1] - point[1], 0.0];
            crate::topple::topple_object(
                list,
                ctx,
                other,
                topple_vector,
                data.topple_force,
                1 | 2,
            )?;
            let info = DamageInfo {
                damage_type: DAMAGE_TYPE_NAMES
                    .iter()
                    .position(|n| *n == "WATER")
                    .expect("a damage type"),
                death_type: DEATH_NAMES
                    .iter()
                    .position(|n| *n == "FLOODED")
                    .expect("a death type"),
                source: Some(object),
                amount: data.damage_amount,
                kill: false,
                status_type: 0,
            };
            crate::body::attempt_damage(list, ctx, other, &info)?;
            // The drawable's `MODELCONDITION_FLOODED` and shadows off are
            // the client's.
            if bridge {
                replace_bridge(list, ctx, other)?;
            }
        }
    }
    Ok(())
}

/// The bridge half of `doDamage`: a `WaterWaveBridge` wreck appears where
/// the bridge object stood, facing the bridge's direction, and the
/// terrain's bridge is deleted.
fn replace_bridge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let Some(template) = ctx.things.find_index(b"WaterWaveBridge") else {
        return Err(crate::ai::unsupported(
            "a wave striking a bridge without a WaterWaveBridge template",
        ));
    };
    let pos = list.objects[object].position;
    let new_bridge = crate::object::new_object(list, ctx, template, None, 0)?;
    let mut angle = 0.0f32;
    let at = crate::bridge::find_bridge_at(list, pos);
    if let Some(at) = at {
        let info = &list.bridges[at].info;
        let v = [info.to[0] - info.from[0], info.to[1] - info.from[1]];
        angle = crate::terrain::to_angle(v);
    }
    crate::object::set_position(list, ctx, new_bridge, pos)?;
    crate::object::set_orientation(list, ctx, new_bridge, angle)?;
    // The bridge particle system and its local transform are the client's.
    // A null `deleteBridge`, as when the terrain has no bridge there, is a
    // no-op in the original.
    if let Some(at) = at {
        crate::bridge::delete_bridge(list, ctx, at)?;
    }
    Ok(())
}

/// `WaveGuideUpdate::update`.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &WaveGuideUpdateModuleData,
) -> io::Result<u32> {
    if state(list, object, module).need_disable {
        state_mut(list, object, module).need_disable = false;
        crate::properties::set_disabled(list, object, DISABLED_DEFAULT, ctx);
        return Ok(UPDATE_SLEEP_NONE);
    }
    if list.objects[object].disabled_mask != 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let frame = ctx.frame;
    if state(list, object, module).active_frame == 0 {
        state_mut(list, object, module).active_frame = frame;
    }
    let active_frame = state(list, object, module).active_frame;
    if (frame.wrapping_sub(active_frame) as f32) < data.wave_delay {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if !state(list, object, module).initialized {
        if !init_wave_guide(list, ctx, object, module, data)? {
            crate::destroy::destroy_object(list, ctx, object)?;
            return Ok(UPDATE_SLEEP_NONE);
        }
        state_mut(list, object, module).initialized = true;
    }
    let splash_sound_frame = state(list, object, module).splash_sound_frame;
    if frame.wrapping_sub(splash_sound_frame) as f32 > SPLASH_SOUND_INTERVAL {
        state_mut(list, object, module).splash_sound_frame = frame;
        // The draw happens before the frequency test, as in the original.
        let value = ctx.random.inclusive_i32(1, 100);
        if value > data.random_splash_sound_frequency {
            // The random splash sound itself is the client's.
        }
    }
    transform_wave_shape(list, ctx, object, module);
    let final_destination = state(list, object, module).final_destination;
    let current = list.objects[object].position;
    let v = [
        final_destination[0] - current[0],
        final_destination[1] - current[1],
    ];
    if v[0] * v[0] + v[1] * v[1] <= PATH_EXTRA_DISTANCE * PATH_EXTRA_DISTANCE {
        // The `WaveSplash01` at the object's transform is the client's.
        crate::destroy::destroy_object(list, ctx, object)?;
        // `TheRadar->refreshTerrain` is the client's.
        return Ok(UPDATE_SLEEP_NONE);
    }
    // `doShapeEffects` (the spray particles' heights) is the client's.
    do_water_motion(list, ctx, object, module, data);
    // `doShoreEffects` (the shore particles) is the client's.
    do_damage(list, ctx, object, module, data)?;
    Ok(UPDATE_SLEEP_NONE)
}
