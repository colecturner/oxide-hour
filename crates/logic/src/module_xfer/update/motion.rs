// Based on EA's PhysicsUpdate.cpp, ToppleUpdate.cpp, StructureCollapseUpdate.cpp,
// StructureToppleUpdate.cpp, TensileFormationUpdate.cpp, WaveGuideUpdate.cpp,
// DynamicGeometryInfoUpdate.cpp, FirestormDynamicGeometryInfoUpdate.cpp,
// and HeightDieUpdate.cpp (each class's xfer); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Physics, falls and shapes that change. The slow deaths in `Update/`
//! (`HelicopterSlowDeathBehavior`, `NeutronMissileSlowDeathBehavior`) are
//! the behavior family's, with their `SlowDeathBehavior` base.
use super::{
    state, unkept_bool, unkept_i32, unkept_zeroes, xfer_coord, xfer_coord2, xfer_ordered,
    xfer_usize_int, ModuleXfer, ModuleXferArgs,
};
use crate::module::ModuleState;
use crate::module_xfer::update_module;
use crate::object_xfer::{invalid, version};
use crate::physics::Physics;
use iron_dunes_core::xfer::{Xfer, XferMode};
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"PhysicsBehavior" => ModuleXfer::with_extras(physics, physics_extras),
        b"RailroadBehavior" => ModuleXfer::with_extras(railroad, railroad_extras),
        b"ToppleUpdate" => ModuleXfer::retail(topple),
        b"StructureCollapseUpdate" => {
            ModuleXfer::with_extras(structure_collapse, structure_collapse_extras)
        }
        b"StructureToppleUpdate" => {
            ModuleXfer::with_extras(structure_topple, structure_topple_extras)
        }
        b"TensileFormationUpdate" => ModuleXfer::with_extras(tensile, tensile_extras),
        b"WaveGuideUpdate" => ModuleXfer::retail(wave_guide),
        b"DynamicGeometryInfoUpdate" => ModuleXfer::retail(dynamic_geometry),
        b"FirestormDynamicGeometryInfoUpdate" => ModuleXfer::retail(firestorm),
        b"HeightDieUpdate" => ModuleXfer::retail(height_die),
        _ => return None,
    })
}

/// `PhysicsBehavior::xfer` version 2 (`PhysicsUpdate.cpp:1836`).
/// `m_turning` is a `PhysicsTurningType` (-1, 0 or 1) in four bytes.
fn physics(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let p = state!(args, ModuleState::Physics(p) => p, "PhysicsBehavior");
    physics_fields(xfer, v, p)
}

/// `PhysicsBehavior::xfer`'s own fields, after its `UpdateModule` base.
fn physics_fields(xfer: &mut dyn Xfer, v: u8, p: &mut Physics) -> io::Result<()> {
    xfer.xfer_real(&mut p.yaw_rate)?;
    xfer.xfer_real(&mut p.roll_rate)?;
    xfer.xfer_real(&mut p.pitch_rate)?;
    xfer_coord(xfer, &mut p.accel)?;
    xfer_coord(xfer, &mut p.prev_accel)?;
    xfer_coord(xfer, &mut p.vel)?;
    if v < 2 {
        super::unkept_coord(xfer, [0.0; 3])?;
    }
    let mut turning = i32::from(p.turning);
    xfer.xfer_int(&mut turning)?;
    p.turning = i8::try_from(turning).map_err(|_| invalid("a turning type out of range"))?;
    xfer.xfer_object_id(&mut p.ignore_collisions_with)?;
    let mut flags = p.flags as i32;
    xfer.xfer_int(&mut flags)?;
    p.flags = flags as u32;
    xfer.xfer_real(&mut p.mass)?;
    xfer.xfer_object_id(&mut p.current_overlap)?;
    xfer.xfer_object_id(&mut p.previous_overlap)?;
    xfer.xfer_unsigned_int(&mut p.motive_force_expires)?;
    xfer.xfer_real(&mut p.extra_bounciness)?;
    xfer.xfer_real(&mut p.extra_friction)?;
    xfer.xfer_real(&mut p.vel_mag)
}

/// `m_lastCollidee`, which retail does not save.
fn physics_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let p = state!(args, ModuleState::Physics(p) => p, "PhysicsBehavior");
    xfer.xfer_object_id(&mut p.last_collidee)
}

/// `RailroadBehavior::xfer` version 3 (`RailroadGuideAIUpdate.cpp:1527`):
/// its `PhysicsBehavior` base, then the train. The track (and whether it
/// was loaded) is not saved: `loadPostProcess` clears the flag, and the
/// locomotive's next update rebuilds the track from the saved anchor
/// waypoint and hitches its saved trailer again. `m_nextStationTask` is
/// only ever the constructor's `DO_NOTHING`.
fn railroad(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::railroad::{ConductorState as C, PullInfo};
    /// `TerrainLogic.h`'s `INVALID_WAYPOINT_ID`.
    const INVALID_WAYPOINT_ID: u32 = 0x7FFF_FFFF;
    fn pull_info(xfer: &mut dyn Xfer, p: &mut PullInfo) -> io::Result<()> {
        version(xfer, 1)?;
        xfer.xfer_real(&mut p.direction)?;
        xfer.xfer_real(&mut p.speed)?;
        xfer.xfer_real(&mut p.track_distance)?;
        xfer_coord(xfer, &mut p.tow_hitch_position)?;
        xfer.xfer_int(&mut p.most_recent_special_point_handle)?;
        xfer.xfer_unsigned_int(&mut p.previous_waypoint)?;
        xfer.xfer_unsigned_int(&mut p.current_waypoint)
    }
    let v = version(xfer, 3)?;
    if v < 2 {
        return Err(invalid("a RailroadBehavior save older than version 2"));
    }
    let physics_version = version(xfer, 2)?;
    update_module(xfer, args)?;
    let r = state!(args, ModuleState::Railroad(r) => r, "RailroadBehavior");
    physics_fields(xfer, physics_version, &mut r.physics)?;
    unkept_i32(xfer, 0)?;
    xfer.xfer_object_id(&mut r.trailer_id)?;
    xfer.xfer_int(&mut r.current_point_handle)?;
    xfer.xfer_int(&mut r.wait_at_station_timer)?;
    xfer.xfer_bool(&mut r.carriages_created)?;
    xfer.xfer_bool(&mut r.has_ever_been_hitched)?;
    xfer.xfer_bool(&mut r.waiting_in_wings)?;
    xfer.xfer_bool(&mut r.end_of_line)?;
    xfer.xfer_bool(&mut r.is_locomotive)?;
    xfer.xfer_bool(&mut r.is_lead_carriage)?;
    xfer.xfer_int(&mut r.wants_to_be_lead_carriage)?;
    xfer.xfer_bool(&mut r.disembark)?;
    xfer.xfer_bool(&mut r.in_tunnel)?;
    xfer_ordered(
        xfer,
        &mut r.conductor_state,
        &[C::ApplyBrakes, C::WaitAtStation, C::Accelerate, C::Coast],
    )?;
    let mut anchor = r.anchor_waypoint_id.unwrap_or(INVALID_WAYPOINT_ID);
    xfer.xfer_unsigned_int(&mut anchor)?;
    r.anchor_waypoint_id = (anchor != INVALID_WAYPOINT_ID).then_some(anchor);
    pull_info(xfer, &mut r.pull)?;
    pull_info(xfer, &mut r.conductor)?;
    if v >= 3 {
        xfer.xfer_bool(&mut r.held)?;
    }
    if xfer.mode() == XferMode::Load {
        // `loadPostProcess`: the track is loaded again on the next update.
        r.track = None;
        r.track_data_loaded = false;
    }
    Ok(())
}

/// The base physics' `m_lastCollidee`, which retail does not save.
fn railroad_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let r = state!(args, ModuleState::Railroad(r) => r, "RailroadBehavior");
    xfer.xfer_object_id(&mut r.physics.last_collidee)
}

/// `ToppleUpdate::xfer` version 1 (`ToppleUpdate.cpp:413`). The bounce FX
/// flag is the client's: the constructor's false.
fn topple(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::topple::ToppleState as T;
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let t = state!(args, ModuleState::Topple(t) => t, "ToppleUpdate");
    xfer.xfer_real(&mut t.angular_velocity)?;
    xfer.xfer_real(&mut t.angular_acceleration)?;
    xfer_coord(xfer, &mut t.topple_direction)?;
    xfer_ordered(xfer, &mut t.state, &[T::Upright, T::Falling, T::Down])?;
    xfer.xfer_real(&mut t.angular_accumulation)?;
    xfer.xfer_real(&mut t.angle_delta_x)?;
    xfer.xfer_int(&mut t.num_angle_delta_x)?;
    unkept_bool(xfer, false)?;
    xfer.xfer_unsigned_int(&mut t.options)?;
    xfer.xfer_object_id(&mut t.stump_id)
}

/// `StructureCollapseUpdate::xfer` version 1
/// (`StructureCollapseUpdate.cpp:371`).
fn structure_collapse(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::death::StructureCollapseState as S;
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::StructureCollapse(s) => s, "StructureCollapseUpdate");
    xfer.xfer_unsigned_int(&mut s.collapse_frame)?;
    xfer.xfer_unsigned_int(&mut s.burst_frame)?;
    xfer_ordered(
        xfer,
        &mut s.state,
        &[
            S::Standing,
            S::WaitingForCollapseStart,
            S::Collapsing,
            S::Done,
        ],
    )?;
    xfer.xfer_real(&mut s.collapse_velocity)?;
    xfer.xfer_real(&mut s.current_height)
}

/// The `SpecialPowerCompletionDie` state the port carries in the collapse
/// state.
fn structure_collapse_extras(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    let s = state!(args, ModuleState::StructureCollapse(s) => s, "StructureCollapseUpdate");
    let mut has = s.special_power_completion.is_some();
    xfer.xfer_bool(&mut has)?;
    let mut c = s
        .special_power_completion
        .unwrap_or(crate::death::SpecialPowerCompletion {
            creator: crate::object::INVALID_ID,
            creator_set: false,
        });
    if has {
        xfer.xfer_object_id(&mut c.creator)?;
        xfer.xfer_bool(&mut c.creator_set)?;
    }
    s.special_power_completion = has.then_some(c);
    Ok(())
}

/// `StructureToppleUpdate::xfer` version 1
/// (`StructureToppleUpdate.cpp:585`).
fn structure_topple(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::structure_topple::StructureToppleState as S;
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::StructureTopple(s) => s, "StructureToppleUpdate");
    xfer.xfer_unsigned_int(&mut s.topple_frame)?;
    xfer_coord2(xfer, &mut s.topple_direction)?;
    xfer_ordered(
        xfer,
        &mut s.state,
        &[
            S::Standing,
            S::WaitingForToppleStart,
            S::Toppling,
            S::WaitingForDone,
            S::Done,
        ],
    )?;
    xfer.xfer_real(&mut s.topple_velocity)?;
    xfer.xfer_real(&mut s.accumulated_angle)?;
    xfer.xfer_real(&mut s.structural_integrity)?;
    xfer.xfer_real(&mut s.last_crushed_location)?;
    xfer.xfer_int(&mut s.next_burst_frame)?;
    xfer_coord(xfer, &mut s.delay_burst_location)
}

/// `m_buildingHeight`, which retail's constructor captures and does not
/// save; after the death the geometry no longer gives it.
fn structure_topple_extras(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    let s = state!(args, ModuleState::StructureTopple(s) => s, "StructureToppleUpdate");
    xfer.xfer_real(&mut s.building_height)
}

/// `TensileFormationUpdate::xfer` version 1
/// (`TensileFormationUpdate.cpp:456`): only `m_enabled`.
fn tensile(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let t = state!(args, ModuleState::TensileFormation(t) => t, "TensileFormationUpdate");
    xfer.xfer_bool(&mut t.enabled)
}

/// The links, inertia, counters and slide elevation, which retail's
/// `xfer` leaves out.
fn tensile_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let t = state!(args, ModuleState::TensileFormation(t) => t, "TensileFormationUpdate");
    for link in &mut t.links {
        xfer.xfer_object_id(&mut link.id)?;
        xfer_coord(xfer, &mut link.tensor)?;
    }
    xfer_coord(xfer, &mut t.inertia)?;
    xfer.xfer_bool(&mut t.links_inited)?;
    xfer.xfer_unsigned_int(&mut t.motionless_counter)?;
    xfer.xfer_unsigned_int(&mut t.life)?;
    xfer.xfer_real(&mut t.lowest_slide_elevation)
}

/// `WaveGuideUpdate::xfer` version 1 (`WaveGuideUpdate.cpp:887`). The
/// shape effects are the client's particle systems: none.
fn wave_guide(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    const MAX_SHAPE_EFFECTS: usize = 3;
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let w = state!(args, ModuleState::WaveGuide(w) => w, "WaveGuideUpdate");
    xfer.xfer_unsigned_int(&mut w.active_frame)?;
    xfer.xfer_bool(&mut w.need_disable)?;
    xfer.xfer_bool(&mut w.initialized)?;
    for p in &mut w.shape_points {
        xfer_coord(xfer, p)?;
    }
    for p in &mut w.transformed_shape_points {
        xfer_coord(xfer, p)?;
    }
    unkept_zeroes(xfer, 4 * w.shape_points.len() * MAX_SHAPE_EFFECTS)?;
    xfer_usize_int(xfer, &mut w.shape_point_count)?;
    xfer.xfer_unsigned_int(&mut w.splash_sound_frame)?;
    xfer_coord(xfer, &mut w.final_destination)
}

/// `DynamicGeometryInfoUpdate::xfer` version 1
/// (`DynamicGeometryInfoUpdate.cpp:204`). Nothing sets or reads
/// `m_direction`; it is written as `FORWARD` (1).
fn dynamic_geometry(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let g = state!(args, ModuleState::DynamicGeometry(g) => g, "DynamicGeometryInfoUpdate");
    xfer.xfer_unsigned_int(&mut g.starting_delay_countdown)?;
    xfer.xfer_unsigned_int(&mut g.time_active)?;
    xfer.xfer_bool(&mut g.started)?;
    xfer.xfer_bool(&mut g.finished)?;
    xfer.xfer_bool(&mut g.reverse_at_transition_time)?;
    unkept_i32(xfer, 1)?;
    xfer.xfer_bool(&mut g.switched_directions)?;
    xfer.xfer_real(&mut g.initial_height)?;
    xfer.xfer_real(&mut g.initial_major_radius)?;
    xfer.xfer_real(&mut g.initial_minor_radius)?;
    xfer.xfer_real(&mut g.final_height)?;
    xfer.xfer_real(&mut g.final_major_radius)?;
    xfer.xfer_real(&mut g.final_minor_radius)
}

/// `FirestormDynamicGeometryInfoUpdate::xfer` version 1
/// (`FirestormDynamicGeometryInfoUpdate.cpp:288`). Its particle systems,
/// effects and scorch are the client's: none, and not yet.
fn firestorm(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    const MAX_FIRESTORM_SYSTEMS: usize = 16;
    version(xfer, 1)?;
    dynamic_geometry(xfer, args)?;
    unkept_zeroes(xfer, 4 * MAX_FIRESTORM_SYSTEMS)?;
    unkept_bool(xfer, false)?;
    unkept_bool(xfer, false)?;
    let g = state!(args, ModuleState::DynamicGeometry(g) => g,
        "FirestormDynamicGeometryInfoUpdate");
    xfer.xfer_unsigned_int(&mut g.last_damage_frame)
}

/// `HeightDieUpdate::xfer` version 2 (`HeightDieUpdate.cpp:290`). The
/// particle systems it destroys are the client's: not yet.
fn height_die(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let h = state!(args, ModuleState::HeightDie(h) => h, "HeightDieUpdate");
    xfer.xfer_bool(&mut h.has_died)?;
    unkept_bool(xfer, false)?;
    xfer_coord(xfer, &mut h.last_position)?;
    if v >= 2 {
        xfer.xfer_unsigned_int(&mut h.earliest_death_frame)?;
    } else if xfer.mode() == XferMode::Load {
        h.earliest_death_frame = 0;
    }
    Ok(())
}
