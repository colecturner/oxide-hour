// Based on EA's SpecialAbilityUpdate.cpp, ParticleUplinkCannonUpdate.cpp,
// SpectreGunshipUpdate.cpp, SpectreGunshipDeploymentUpdate.cpp,
// BattlePlanUpdate.cpp, MissileLauncherBuildingUpdate.cpp, StealthUpdate.cpp
// and NeutronMissileUpdate.cpp (each class's xfer); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The special power updates, stealth and the neutron missile. Each
//! special power update's module pointer is found again by
//! `onObjectCreated`, as retail's comments say, so it is not saved.
use super::{
    state, unkept_bool, unkept_coord, unkept_real, unkept_u32, unkept_zeroes, xfer_coord,
    xfer_opt_index, xfer_ordered, xfer_thing_template, ModuleXfer, ModuleXferArgs,
};
use crate::module::ModuleState;
use crate::module_xfer::update_module;
use crate::object_xfer::{invalid, version, xfer_bit_names};
use oxide_hour_core::xfer::{Xfer, XferMode};
use oxide_hour_data::thing::KIND_OF_NAMES;
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"SpecialAbilityUpdate" => ModuleXfer::retail(special_ability),
        b"ParticleUplinkCannonUpdate" => ModuleXfer::with_extras(uplink, uplink_extras),
        b"SpectreGunshipUpdate" => ModuleXfer::retail(spectre),
        b"SpectreGunshipDeploymentUpdate" => ModuleXfer::retail(spectre_deployment),
        b"BattlePlanUpdate" => ModuleXfer::retail(battle_plan),
        b"MissileLauncherBuildingUpdate" => ModuleXfer::retail(missile_launcher),
        b"StealthUpdate" => ModuleXfer::with_extras(stealth, stealth_extras),
        b"NeutronMissileUpdate" => ModuleXfer::with_extras(neutron_missile, neutron_extras),
        _ => return None,
    })
}

/// `SpecialAbilityUpdate::xfer` version 1 (`SpecialAbilityUpdate.cpp:2011`).
/// `m_locationCount` is only ever reset to 0; `m_specialObjectEntries`
/// counts the special objects; `m_captureFlashPhase` is the capture's
/// flash counter.
fn special_ability(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::special_ability::PackingState as P;
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::SpecialAbility(s) => s, "SpecialAbilityUpdate");
    xfer.xfer_bool(&mut s.active)?;
    xfer.xfer_unsigned_int(&mut s.prep_frames)?;
    xfer.xfer_unsigned_int(&mut s.anim_frames)?;
    xfer.xfer_object_id(&mut s.target)?;
    xfer_coord(xfer, &mut s.target_pos)?;
    super::unkept_i32(xfer, 0)?;
    if xfer.mode() == XferMode::Load {
        // Retail loads into the constructor's empty list.
        s.special_object_ids.clear();
    }
    xfer.xfer_stl_object_id_list(&mut s.special_object_ids)?;
    unkept_u32(xfer, s.special_object_ids.len() as u32)?;
    xfer.xfer_bool(&mut s.no_target_command)?;
    xfer_ordered(
        xfer,
        &mut s.packing,
        &[P::None, P::Packing, P::Unpacking, P::Packed, P::Unpacked],
    )?;
    xfer.xfer_bool(&mut s.facing_initiated)?;
    xfer.xfer_bool(&mut s.facing_complete)?;
    xfer.xfer_bool(&mut s.within_start_ability_range)?;
    xfer.xfer_bool(&mut s.do_disable_fx_particles)?;
    xfer.xfer_real(&mut s.capture_flash_phase)
}

/// `ParticleUplinkCannonUpdate::xfer` version 3
/// (`ParticleUplinkCannonUpdate.cpp:1350`). The port keeps no `m_frames`,
/// particle systems, beams' drawables, node positions or bone caches,
/// which only the client's effects use: the constructor's values (no IDs,
/// zero positions, identity orientations, nothing cached).
fn uplink(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::particle_uplink::{LaserStatus as L, UplinkStatus as U};
    const MAX_OUTER_NODES: usize = 16;
    let v = version(xfer, 3)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::Uplink(s) => s, "ParticleUplinkCannonUpdate");
    xfer_ordered(
        xfer,
        &mut s.status,
        &[
            U::Idle,
            U::Charging,
            U::Preparing,
            U::AlmostReady,
            U::ReadyToFire,
            U::Prefire,
            U::Firing,
            U::Postfire,
            U::Packing,
        ],
    )?;
    xfer_ordered(
        xfer,
        &mut s.laser_status,
        &[L::None, L::Born, L::Decaying, L::Dead],
    )?;
    unkept_u32(xfer, 0)?;
    unkept_zeroes(xfer, 4 * MAX_OUTER_NODES)?;
    unkept_zeroes(xfer, 4 * MAX_OUTER_NODES)?;
    unkept_u32(xfer, 0)?;
    unkept_u32(xfer, 0)?;
    unkept_zeroes(xfer, 4)?;
    unkept_zeroes(xfer, 4)?;
    for _ in 0..MAX_OUTER_NODES {
        unkept_coord(xfer, [0.0; 3])?;
    }
    for _ in 0..MAX_OUTER_NODES {
        // `Matrix3D::Make_Identity`, its twelve reals raw.
        for row in 0..3 {
            for col in 0..4 {
                unkept_real(xfer, if row == col { 1.0 } else { 0.0 })?;
            }
        }
    }
    unkept_coord(xfer, [0.0; 3])?;
    unkept_coord(xfer, [0.0; 3])?;
    xfer_coord(xfer, &mut s.override_target_destination)?;
    unkept_bool(xfer, false)?;
    unkept_bool(xfer, false)?;
    xfer.xfer_bool(&mut s.invalid_settings)?;
    xfer_coord(xfer, &mut s.initial_target_position)?;
    xfer_coord(xfer, &mut s.current_target_position)?;
    xfer.xfer_unsigned_int(&mut s.scorch_marks_made)?;
    xfer.xfer_unsigned_int(&mut s.next_scorch_mark_frame)?;
    xfer.xfer_unsigned_int(&mut s.next_launch_fx_frame)?;
    xfer.xfer_unsigned_int(&mut s.damage_pulses_made)?;
    xfer.xfer_unsigned_int(&mut s.next_damage_pulse_frame)?;
    xfer.xfer_unsigned_int(&mut s.start_attack_frame)?;
    // Retail works an old save's decay frame out from the data; this
    // reads only version 3.
    xfer.xfer_unsigned_int(&mut s.start_decay_frame)?;
    xfer.xfer_unsigned_int(&mut s.last_driving_click_frame)?;
    xfer.xfer_unsigned_int(&mut s.second_last_driving_click_frame)?;
    if v >= 3 {
        xfer.xfer_bool(&mut s.manual_target_mode)?;
        xfer.xfer_bool(&mut s.scripted_waypoint_mode)?;
        xfer.xfer_unsigned_int(&mut s.next_dest_waypoint_id)?;
    }
    Ok(())
}

/// The orbital beam the port keeps on the module: whether it was made and
/// its `LaserUpdate` widening and decaying, which retail saves with the
/// beam's drawable.
fn uplink_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let s = state!(args, ModuleState::Uplink(s) => s, "ParticleUplinkCannonUpdate");
    xfer.xfer_bool(&mut s.beam_exists)?;
    xfer.xfer_real(&mut s.laser_width_scalar)?;
    xfer.xfer_bool(&mut s.laser_widening)?;
    xfer.xfer_unsigned_int(&mut s.laser_widen_start_frame)?;
    xfer.xfer_unsigned_int(&mut s.laser_widen_finish_frame)?;
    xfer.xfer_bool(&mut s.laser_decaying)?;
    xfer.xfer_unsigned_int(&mut s.laser_decay_start_frame)?;
    xfer.xfer_unsigned_int(&mut s.laser_decay_finish_frame)
}

/// `SpectreGunshipUpdate::xfer` version 2 (`SpectreGunshipUpdate.cpp:862`).
fn spectre(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::spectre::GunshipStatus as G;
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::Spectre(s) => s, "SpectreGunshipUpdate");
    xfer_coord(xfer, &mut s.initial_target_position)?;
    xfer_coord(xfer, &mut s.override_target_destination)?;
    xfer_coord(xfer, &mut s.satellite_position)?;
    xfer_ordered(
        xfer,
        &mut s.status,
        &[G::Inserting, G::Orbiting, G::Departing, G::Idle],
    )?;
    xfer.xfer_unsigned_int(&mut s.orbit_escape_frame)?;
    if v < 2 {
        return Err(invalid("a SpectreGunshipUpdate version 1 (raw decals)"));
    }
    xfer_coord(xfer, &mut s.gattling_target_position)?;
    xfer_coord(xfer, &mut s.position_to_shoot_at)?;
    xfer.xfer_unsigned_int(&mut s.ok_to_fire_howitzer_counter)?;
    xfer.xfer_object_id(&mut s.gattling_id)
}

/// `SpectreGunshipDeploymentUpdate::xfer` version 1
/// (`SpectreGunshipDeploymentUpdate.cpp:311`).
fn spectre_deployment(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::SpectreDeployment(s) => s,
        "SpectreGunshipDeploymentUpdate");
    xfer.xfer_object_id(&mut s.gunship_id)
}

/// `BattlePlanUpdate::xfer` version 1 (`BattlePlanUpdate.cpp:886`). Retail
/// extends `UpdateModule` directly. The vision object is not modelled:
/// the constructor's `INVALID_ID`.
fn battle_plan(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::battle_plan::{Plan, TransitionStatus as T};
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::BattlePlan(s) => s, "BattlePlanUpdate");
    let plans = [
        None,
        Some(Plan::Bombardment),
        Some(Plan::HoldTheLine),
        Some(Plan::SearchAndDestroy),
    ];
    xfer_ordered(xfer, &mut s.current_plan, &plans)?;
    xfer_ordered(xfer, &mut s.desired_plan, &plans)?;
    xfer_ordered(xfer, &mut s.plan_affecting_army, &plans)?;
    xfer_ordered(
        xfer,
        &mut s.status,
        &[T::Idle, T::Unpacking, T::Active, T::Packing],
    )?;
    xfer.xfer_unsigned_int(&mut s.next_ready_frame)?;
    xfer.xfer_bool(&mut s.invalid_settings)?;
    xfer.xfer_bool(&mut s.centering_turret)?;
    let b = &mut s.bonuses;
    xfer.xfer_real(&mut b.armor_scalar)?;
    xfer.xfer_int(&mut b.bombardment)?;
    xfer.xfer_int(&mut b.search_and_destroy)?;
    xfer.xfer_int(&mut b.hold_the_line)?;
    xfer.xfer_real(&mut b.sight_range_scalar)?;
    xfer_bit_names(xfer, &mut b.valid_kind_of, &KIND_OF_NAMES)?;
    xfer_bit_names(xfer, &mut b.invalid_kind_of, &KIND_OF_NAMES)?;
    unkept_u32(xfer, crate::object::INVALID_ID)
}

/// `MissileLauncherBuildingUpdate::xfer` version 1
/// (`MissileLauncherBuildingUpdate.cpp:295`).
fn missile_launcher(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::special_power::DoorState as D;
    let order = [
        D::Closed,
        D::Opening,
        D::Open,
        D::WaitingToClose,
        D::Closing,
    ];
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::MissileLauncher(s) => s, "MissileLauncherBuildingUpdate");
    xfer_ordered(xfer, &mut s.door_state, &order)?;
    xfer_ordered(xfer, &mut s.timeout_state, &order)?;
    xfer.xfer_unsigned_int(&mut s.timeout_frame)
}

/// `StealthUpdate::xfer` version 2 (`StealthUpdate.cpp:1139`). The pulse
/// phase and its rate are the client's: the constructor's 0.2 rate, and 0
/// for the client random phase.
fn stealth(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let ModuleState::Stealth {
        stealth_allowed_frame,
        enabled,
        detection_expires_frame,
        disguise_as_player_index,
        ..
    } = args.state()
    else {
        return Err(invalid("a StealthUpdate without its state"));
    };
    xfer.xfer_unsigned_int(stealth_allowed_frame)?;
    xfer.xfer_unsigned_int(detection_expires_frame)?;
    xfer.xfer_bool(enabled)?;
    unkept_real(xfer, 0.2)?;
    unkept_real(xfer, 0.0)?;
    xfer.xfer_int(disguise_as_player_index)?;
    let mut template = match args.state() {
        ModuleState::Stealth {
            disguise_as_template,
            ..
        } => *disguise_as_template,
        _ => unreachable!(),
    };
    xfer_thing_template(xfer, args, &mut template)?;
    let ModuleState::Stealth {
        disguise_as_template,
        frames_granted,
        transitioning_to_disguise,
        disguised,
        disguise_transition_frames,
        disguise_halfpoint_reached,
        ..
    } = args.state()
    else {
        unreachable!()
    };
    *disguise_as_template = template;
    xfer.xfer_unsigned_int(disguise_transition_frames)?;
    xfer.xfer_bool(disguise_halfpoint_reached)?;
    xfer.xfer_bool(transitioning_to_disguise)?;
    xfer.xfer_bool(disguised)?;
    if v >= 2 {
        xfer.xfer_unsigned_int(frames_granted)?;
    }
    Ok(())
}

/// `m_nextBlackMarketCheckFrame`, which retail does not save, and the
/// template of the drawable a disguise bound.
fn stealth_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let ModuleState::Stealth {
        next_black_market_check_frame,
        drawable_template,
        ..
    } = args.state()
    else {
        return Err(invalid("a StealthUpdate without its state"));
    };
    xfer.xfer_unsigned_int(next_black_market_check_frame)?;
    xfer_opt_index(xfer, drawable_template)
}

/// `NeutronMissileUpdate::xfer` version 1 (`NeutronMissileUpdate.cpp:548`).
/// The launch attachment is written as retail keeps it (`PRIMARY_WEAPON`
/// and barrel 0 until launched); the delivery decal writes nothing; the
/// exhaust template is the client's, written as none.
fn neutron_missile(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::ai::missile::NeutronMissileState as N;
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::NeutronMissile(s) => s, "NeutronMissileUpdate");
    xfer_ordered(
        xfer,
        &mut s.state,
        &[N::Prelaunch, N::Launch, N::Attack, N::Dead],
    )?;
    xfer_coord(xfer, &mut s.target_pos)?;
    xfer_coord(xfer, &mut s.intermed_pos)?;
    xfer.xfer_object_id(&mut s.launcher)?;
    let (slot, barrel) = s.launch_attach.unwrap_or((0, 0));
    unkept_u32(xfer, slot as u32)?;
    super::unkept_i32(xfer, barrel as i32)?;
    xfer_coord(xfer, &mut s.accel)?;
    xfer_coord(xfer, &mut s.vel)?;
    xfer.xfer_unsigned_int(&mut s.state_timestamp)?;
    xfer.xfer_bool(&mut s.is_launched)?;
    xfer.xfer_bool(&mut s.is_armed)?;
    xfer.xfer_real(&mut s.no_turn_dist_left)?;
    xfer.xfer_bool(&mut s.reached_intermediate_pos)?;
    xfer.xfer_unsigned_int(&mut s.frame_at_launch)?;
    xfer.xfer_real(&mut s.height_at_launch)?;
    let mut exhaust = Vec::new();
    xfer.xfer_ascii_string(&mut exhaust)?;
    Ok(())
}

/// The launch transform and attachment the port resolves, which retail
/// works out again on its first update.
fn neutron_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let s = state!(args, ModuleState::NeutronMissile(s) => s, "NeutronMissileUpdate");
    let mut has = s.launch_transform.is_some();
    xfer.xfer_bool(&mut has)?;
    if has {
        let m = s
            .launch_transform
            .get_or_insert(crate::art::Matrix3D([[0.0; 4]; 3]));
        for c in m.0.iter_mut().flatten() {
            xfer.xfer_real(c)?;
        }
    } else {
        s.launch_transform = None;
    }
    let mut has = s.launch_attach.is_some();
    xfer.xfer_bool(&mut has)?;
    let (mut slot, mut barrel) = s.launch_attach.unwrap_or((0, 0));
    if has {
        let mut a = slot as u32;
        let mut b = barrel as u32;
        xfer.xfer_unsigned_int(&mut a)?;
        xfer.xfer_unsigned_int(&mut b)?;
        slot = a as usize;
        barrel = b as usize;
    }
    if xfer.mode() == XferMode::Load {
        s.launch_attach = has.then_some((slot, barrel));
    }
    Ok(())
}
