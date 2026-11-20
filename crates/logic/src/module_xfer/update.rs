// Based on EA's Source/GameLogic/Object/Update/*.cpp (each update class's
// xfer, AIUpdate excepted), PhysicsUpdate.cpp (PhysicsBehavior::xfer),
// EMPUpdate.cpp (LeafletDropBehavior::xfer) and
// Behavior/CountermeasuresBehavior.cpp;
// see reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The update module classes' `xfer`s: every class whose `xfer` is in
//! retail's `Update/` directory but the `AIUpdateInterface` family, with
//! `PhysicsBehavior`, `LeafletDropBehavior` and `CountermeasuresBehavior`.
//! `HordeUpdate` and the two slow deaths in `Update/` are the behavior
//! family's.
//!
//! Line numbers cite `Source/GameLogic/Object/Update/` unless a path is
//! given. Retail fields the port does not model are written as retail would
//! hold them (the constructor's value, or one the port's state gives) and
//! ignored on load; what the port keeps beyond retail's layout goes in the
//! class's extras.
use super::{update_module, upgrade_mux, ModuleXfer, ModuleXferArgs};
use crate::module::ModuleState;
use crate::object_xfer::{invalid, version};
use oxide_hour_core::xfer::{Coord2D, Coord3D, RGBColor, Xfer, XferMode};
use oxide_hour_data::module::ModuleData;
use std::io;

mod motion;
mod production;
mod special;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    if let Some(found) = production::lookup(class)
        .or_else(|| special::lookup(class))
        .or_else(|| motion::lookup(class))
    {
        return Some(found);
    }
    Some(match class {
        b"AssistedTargetingUpdate"
        | b"BaseRegenerateUpdate"
        | b"FireSpreadUpdate"
        | b"WeaponBonusUpdate" => ModuleXfer::retail(plain_update),
        b"AnimationSteeringUpdate" => {
            ModuleXfer::with_extras(plain_update, animation_steering_extras)
        }
        b"AutoDepositUpdate" => ModuleXfer::retail(auto_deposit),
        b"AutoFindHealingUpdate" => ModuleXfer::retail(auto_find_healing),
        b"BoneFXUpdate" => ModuleXfer::retail(bone_fx),
        b"CheckpointUpdate" => ModuleXfer::retail(checkpoint),
        b"CleanupHazardUpdate" => ModuleXfer::retail(cleanup_hazard),
        b"CommandButtonHuntUpdate" => ModuleXfer::retail(command_button_hunt),
        b"DeletionUpdate" => ModuleXfer::retail(deletion),
        b"DemoTrapUpdate" => ModuleXfer::with_extras(demo_trap, demo_trap_extras),
        b"DynamicShroudClearingRangeUpdate" => {
            ModuleXfer::with_extras(shroud_range, shroud_range_extras)
        }
        b"EMPUpdate" => ModuleXfer::with_extras(emp, emp_extras),
        b"LeafletDropBehavior" => ModuleXfer::with_extras(leaflet, leaflet_extras),
        b"EnemyNearUpdate" => ModuleXfer::retail(enemy_near),
        b"FireOCLAfterWeaponCooldownUpdate" => ModuleXfer::retail(fire_ocl),
        b"FireWeaponUpdate" => ModuleXfer::retail(fire_weapon),
        b"FlammableUpdate" => ModuleXfer::retail(flammable),
        b"FloatUpdate" => ModuleXfer::retail(float),
        b"HijackerUpdate" => ModuleXfer::retail(hijacker),
        b"LifetimeUpdate" => ModuleXfer::retail(lifetime),
        b"MobMemberSlavedUpdate" => ModuleXfer::retail(mob_member_slaved),
        b"OCLUpdate" => ModuleXfer::retail(ocl),
        b"PilotFindVehicleUpdate" => ModuleXfer::retail(pilot_find_vehicle),
        b"PointDefenseLaserUpdate" => ModuleXfer::retail(point_defense_laser),
        b"PowerPlantUpdate" => ModuleXfer::retail(power_plant),
        b"ProjectileStreamUpdate" => {
            ModuleXfer::with_extras(projectile_stream, projectile_stream_extras)
        }
        b"ProneUpdate" => ModuleXfer::retail(prone),
        b"RadarUpdate" => ModuleXfer::retail(radar),
        b"RadiusDecalUpdate" => ModuleXfer::retail(radius_decal),
        b"SlavedUpdate" => ModuleXfer::retail(slaved),
        b"SmartBombTargetHomingUpdate" => ModuleXfer::with_extras(plain_update, smart_bomb_extras),
        b"SpyVisionUpdate" => ModuleXfer::with_extras(spy_vision, spy_vision_extras),
        b"StealthDetectorUpdate" => ModuleXfer::retail(stealth_detector),
        b"StickyBombUpdate" => ModuleXfer::retail(sticky_bomb),
        b"CountermeasuresBehavior" => {
            ModuleXfer::with_extras(countermeasures, countermeasures_extras)
        }
        _ => return None,
    })
}

// ---------------------------------------------------------------------
// Shared pieces.

/// The class's state, or an error naming the class.
macro_rules! state {
    ($args:expr, $pat:pat => $out:expr, $class:literal) => {
        match $args.state() {
            $pat => $out,
            _ => return Err(invalid(concat!("a ", $class, " without its state"))),
        }
    };
}
pub(crate) use state;

/// A `Coord3D` the port keeps as an array.
pub(super) fn xfer_coord(xfer: &mut dyn Xfer, v: &mut [f32; 3]) -> io::Result<()> {
    let mut c = Coord3D {
        x: v[0],
        y: v[1],
        z: v[2],
    };
    xfer.xfer_coord3d(&mut c)?;
    *v = [c.x, c.y, c.z];
    Ok(())
}

/// A `Coord2D` the port keeps as an array.
pub(super) fn xfer_coord2(xfer: &mut dyn Xfer, v: &mut [f32; 2]) -> io::Result<()> {
    let mut c = Coord2D { x: v[0], y: v[1] };
    xfer.xfer_coord2d(&mut c)?;
    *v = [c.x, c.y];
    Ok(())
}

/// A retail enum written with `xferUser` (four bytes), the port's variants
/// listed in retail's order.
pub(super) fn xfer_ordered<T: Copy + PartialEq>(
    xfer: &mut dyn Xfer,
    value: &mut T,
    order: &[T],
) -> io::Result<()> {
    let mut index = order
        .iter()
        .position(|o| o == value)
        .ok_or_else(|| invalid("an enum variant without a retail value"))?
        as u32;
    xfer.xfer_unsigned_int(&mut index)?;
    *value = *order
        .get(index as usize)
        .ok_or_else(|| invalid(format!("an enum value {index} out of range")))?;
    Ok(())
}

/// A `usize` count or index retail keeps as an `Int`.
pub(super) fn xfer_usize_int(xfer: &mut dyn Xfer, value: &mut usize) -> io::Result<()> {
    let mut v = i32::try_from(*value).map_err(|_| invalid("a count past an Int"))?;
    xfer.xfer_int(&mut v)?;
    *value = usize::try_from(v).map_err(|_| invalid("a negative count"))?;
    Ok(())
}

/// A 128-bit mask in the port's extras.
pub(super) fn xfer_bits(xfer: &mut dyn Xfer, bits: &mut u128) -> io::Result<()> {
    let mut halves = [(*bits >> 64) as u64 as i64, *bits as u64 as i64];
    for h in &mut halves {
        xfer.xfer_int64(h)?;
    }
    *bits = (u128::from(halves[0] as u64) << 64) | u128::from(halves[1] as u64);
    Ok(())
}

/// An optional index in the port's extras, -1 for none.
pub(super) fn xfer_opt_index(xfer: &mut dyn Xfer, value: &mut Option<usize>) -> io::Result<()> {
    let mut v = match *value {
        Some(i) => i32::try_from(i).map_err(|_| invalid("an index past an Int"))?,
        None => -1,
    };
    xfer.xfer_int(&mut v)?;
    *value = usize::try_from(v).ok();
    Ok(())
}

/// A thing template by its name, empty for none, as retail writes a
/// `const ThingTemplate *`.
pub(super) fn xfer_thing_template(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
    template: &mut Option<usize>,
) -> io::Result<()> {
    let things = args.ctx.things;
    let mut name = template
        .map(|t| things.templates[t].name.clone())
        .unwrap_or_default();
    xfer.xfer_ascii_string(&mut name)?;
    if xfer.mode() == XferMode::Load {
        *template = if name.is_empty() {
            None
        } else {
            Some(
                things
                    .templates
                    .iter()
                    .position(|t| t.name == name)
                    .ok_or_else(|| {
                        invalid(format!(
                            "Unknown template '{}'",
                            String::from_utf8_lossy(&name)
                        ))
                    })?,
            )
        };
    }
    Ok(())
}

/// The module's data.
pub(super) fn data<'c>(args: &ModuleXferArgs<'_, 'c>) -> io::Result<&'c ModuleData> {
    crate::upgrade::module_data(args.list, args.ctx, args.object, args.module)
        .ok_or_else(|| invalid("a behavior module without data"))
}

/// A field retail writes that the port does not keep: written as given,
/// ignored on load.
pub(super) fn unkept_bool(xfer: &mut dyn Xfer, value: bool) -> io::Result<()> {
    let mut v = value;
    xfer.xfer_bool(&mut v)
}

pub(super) fn unkept_u32(xfer: &mut dyn Xfer, value: u32) -> io::Result<()> {
    let mut v = value;
    xfer.xfer_unsigned_int(&mut v)
}

pub(super) fn unkept_i32(xfer: &mut dyn Xfer, value: i32) -> io::Result<()> {
    let mut v = value;
    xfer.xfer_int(&mut v)
}

pub(super) fn unkept_real(xfer: &mut dyn Xfer, value: f32) -> io::Result<()> {
    let mut v = value;
    xfer.xfer_real(&mut v)
}

pub(super) fn unkept_coord(xfer: &mut dyn Xfer, value: [f32; 3]) -> io::Result<()> {
    let mut v = value;
    xfer_coord(xfer, &mut v)
}

/// `n` bytes of an `xferUser` block whose values the port does not keep
/// (particle system and drawable IDs, `INVALID_...` being 0).
pub(super) fn unkept_zeroes(xfer: &mut dyn Xfer, n: usize) -> io::Result<()> {
    let mut bytes = vec![0u8; n];
    xfer.xfer_user(&mut bytes)
}

/// An update whose own `xfer` adds only its version (1).
/// `AnimationSteeringUpdate.cpp:155`, `AssistedTargetingUpdate.cpp:175`,
/// `BaseRenerateUpdate.cpp:164`, `FireSpreadUpdate.cpp:198`,
/// `SmartBombTargetHomingUpdate.cpp:129`, `WeaponBonusUpdate.cpp:184`.
fn plain_update(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)
}

// ---------------------------------------------------------------------
// The classes.

/// `AnimationSteeringUpdate`'s `m_currentTurnAnim` and
/// `m_nextTransitionFrame`, which retail does not save.
fn animation_steering_extras(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    let (anim, frame) = state!(args, ModuleState::AnimationSteering {
        current_turn_anim,
        next_transition_frame,
    } => (current_turn_anim, next_transition_frame), "AnimationSteeringUpdate");
    xfer_bits(xfer, anim)?;
    xfer.xfer_unsigned_int(frame)
}

/// `AutoDepositUpdate::xfer` version 2 (`AutoDepositUpdate.cpp:260`).
fn auto_deposit(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::AutoDeposit(s) => s, "AutoDepositUpdate");
    xfer.xfer_unsigned_int(&mut s.deposit_on_frame)?;
    xfer.xfer_bool(&mut s.award_initial_capture_bonus)?;
    if v > 1 {
        xfer.xfer_bool(&mut s.initialized)?;
    }
    Ok(())
}

/// `AutoFindHealingUpdate::xfer` version 1 (`AutoFindHealingUpdate.cpp:203`).
fn auto_find_healing(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let frames = state!(args, ModuleState::AutoFindHealing { next_scan_frames } => next_scan_frames,
        "AutoFindHealingUpdate");
    xfer.xfer_int(frames)
}

/// `BoneFXUpdate::xfer` version 1 (`BoneFXUpdate.cpp:572`). The port keeps
/// the FX and OCL timers of the current body state only; the other states'
/// rows are written as the constructor's -1. The particle systems, their
/// timers and the bone positions are the client's: no systems, -1 timers,
/// zero positions and no bones resolved.
fn bone_fx(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    const STATES: usize = 4; // BODYDAMAGETYPE_COUNT
    const BONES: usize = oxide_hour_data::module::BONE_FX_MAX_BONES;
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::BoneFx(s) => s, "BoneFXUpdate");
    let mut systems = 0u16;
    xfer.xfer_unsigned_short(&mut systems)?;
    for _ in 0..systems {
        unkept_zeroes(xfer, 4)?;
    }
    if s.body_state >= STATES {
        return Err(invalid("a BoneFXUpdate body state out of range"));
    }
    // Every state's rows, the current one the port's.
    let mut fx = [[-1; BONES]; STATES];
    let mut ocl = [[-1; BONES]; STATES];
    fx[s.body_state] = s.next_fx_frame;
    ocl[s.body_state] = s.next_ocl_frame;
    for rows in [&mut fx, &mut ocl] {
        for timer in rows.iter_mut().flatten() {
            xfer.xfer_int(timer)?;
        }
    }
    for _ in 0..STATES * BONES {
        unkept_i32(xfer, -1)?;
    }
    for _ in 0..3 * STATES * BONES {
        unkept_coord(xfer, [0.0; 3])?;
    }
    let mut cur = s.body_state as u32;
    xfer.xfer_unsigned_int(&mut cur)?;
    let cur = cur as usize;
    if cur >= STATES {
        return Err(invalid("a BoneFXUpdate body state out of range"));
    }
    s.body_state = cur;
    s.next_fx_frame = fx[cur];
    s.next_ocl_frame = ocl[cur];
    unkept_zeroes(xfer, STATES)?;
    xfer.xfer_bool(&mut s.active)
}

/// `CheckpointUpdate::xfer` version 1 (`CheckpointUpdate.cpp:189`).
fn checkpoint(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let (ally, enemy, delay, radius) = state!(args, ModuleState::Checkpoint {
        ally_near,
        enemy_near,
        enemy_scan_delay,
        max_minor_radius,
    } => (ally_near, enemy_near, enemy_scan_delay, max_minor_radius), "CheckpointUpdate");
    xfer.xfer_bool(enemy)?;
    xfer.xfer_bool(ally)?;
    xfer.xfer_real(radius)?;
    xfer.xfer_unsigned_int(delay)
}

/// `CleanupHazardUpdate::xfer` version 1 (`CleanupHazardUpdate.cpp:333`).
/// The weapon template is found again by `onObjectCreated`.
fn cleanup_hazard(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::CleanupHazard {
        best_target,
        next_scan_frames,
        next_shot_available_in_frames,
        in_range,
        move_range,
        pos,
    } = args.state()
    else {
        return Err(invalid("a CleanupHazardUpdate without its state"));
    };
    xfer.xfer_object_id(best_target)?;
    xfer.xfer_bool(in_range)?;
    xfer.xfer_int(next_scan_frames)?;
    xfer.xfer_int(next_shot_available_in_frames)?;
    xfer_coord(xfer, pos)?;
    xfer.xfer_real(move_range)
}

/// `CommandButtonHuntUpdate::xfer` version 1
/// (`CommandButtonHuntUpdate.cpp:415`): the button by its name. Retail
/// keeps the name of a button the command set lacks; the port keeps no
/// such button, so its name is written empty. A load finds the button
/// among the command buttons by name.
fn command_button_hunt(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let commands = args.ctx.commands;
    let button = state!(args, ModuleState::CommandButtonHunt { button } => button,
        "CommandButtonHuntUpdate");
    let mut name = button
        .map(|b| commands.buttons[b].name.clone())
        .unwrap_or_default();
    xfer.xfer_ascii_string(&mut name)?;
    if xfer.mode() == XferMode::Load {
        *button = if name.is_empty() {
            None
        } else {
            commands.buttons.iter().position(|b| b.name == name)
        };
    }
    Ok(())
}

/// `DeletionUpdate::xfer` version 1 (`DeletionUpdate.cpp:125`).
fn deletion(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let die_frame =
        state!(args, ModuleState::Deletion { die_frame } => die_frame, "DeletionUpdate");
    xfer.xfer_unsigned_int(die_frame)
}

/// `DemoTrapUpdate::xfer` version 1 (`DemoTrapUpdate.cpp:293`).
fn demo_trap(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::DemoTrap(s) => s, "DemoTrapUpdate");
    xfer.xfer_int(&mut s.next_scan_frames)?;
    xfer.xfer_bool(&mut s.detonated)
}

/// The weapon slot and set the port mirrors from the object's weapon set.
fn demo_trap_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let s = state!(args, ModuleState::DemoTrap(s) => s, "DemoTrapUpdate");
    xfer_usize_int(xfer, &mut s.current_slot)?;
    xfer_opt_index(xfer, &mut s.weapon_set)
}

/// `DynamicShroudClearingRangeUpdate::xfer` version 1
/// (`DynamicShroudClearingRangeUpdate.cpp:352`). `m_totalFrames` is the
/// constructor's, from the data; `m_decalsCreated` and
/// `m_visionChangePerInterval` (left at 0 by retail) are the client's.
fn shroud_range(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let total = match data(args)? {
        ModuleData::DynamicShroudClearingRangeUpdate(d) => {
            (d.shrink_delay.wrapping_add(d.shrink_time) as i32).max(1)
        }
        _ => {
            return Err(invalid(
                "a DynamicShroudClearingRangeUpdate without its data",
            ))
        }
    };
    let s = state!(args, ModuleState::ShroudRange(s) => s, "DynamicShroudClearingRangeUpdate");
    xfer.xfer_int(&mut s.state_count_down)?;
    unkept_i32(xfer, total)?;
    xfer.xfer_unsigned_int(&mut s.grow_start_deadline)?;
    xfer.xfer_unsigned_int(&mut s.sustain_deadline)?;
    xfer.xfer_unsigned_int(&mut s.shrink_start_deadline)?;
    xfer.xfer_unsigned_int(&mut s.done_forever_frame)?;
    xfer.xfer_unsigned_int(&mut s.change_interval_countdown)?;
    unkept_bool(xfer, false)?;
    unkept_real(xfer, 0.0)?;
    xfer.xfer_real(&mut s.native_clearing_range)?;
    xfer.xfer_real(&mut s.current_clearing_range)
}

/// `m_state`, which retail does not save.
fn shroud_range_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::shroud_range::ShroudRangeState as S;
    let s = state!(args, ModuleState::ShroudRange(s) => s, "DynamicShroudClearingRangeUpdate");
    xfer_ordered(
        xfer,
        &mut s.state,
        &[
            S::NotStartedYet,
            S::Growing,
            S::Sustaining,
            S::Shrinking,
            S::DoneForever,
            S::Sleeping,
        ],
    )
}

/// `EMPUpdate::xfer` version 1 (`EMPUpdate.cpp:380`): only its version;
/// retail extends no base class and keeps none of its fields.
fn emp(xfer: &mut dyn Xfer, _args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    Ok(())
}

/// The update schedule and every field, which retail's `EMPUpdate::xfer`
/// leaves out.
fn emp_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    update_module(xfer, args)?;
    let ModuleState::Emp {
        current_scale,
        die_frame,
        tint_env_play_frame,
        tint_env_fade_frames,
        target_scale,
    } = args.state()
    else {
        return Err(invalid("an EMPUpdate without its state"));
    };
    xfer.xfer_real(current_scale)?;
    xfer.xfer_unsigned_int(die_frame)?;
    xfer.xfer_unsigned_int(tint_env_play_frame)?;
    xfer.xfer_unsigned_int(tint_env_fade_frames)?;
    xfer.xfer_real(target_scale)
}

/// `LeafletDropBehavior::xfer` version 1 (`EMPUpdate.cpp:546`): its
/// version and `m_startFrame`; retail extends no base class.
fn leaflet(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let start = state!(args, ModuleState::Leaflet { start_frame, .. } => start_frame,
        "LeafletDropBehavior");
    xfer.xfer_unsigned_int(start)
}

/// The update schedule and `m_fxFired`, which retail leaves out.
fn leaflet_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    update_module(xfer, args)?;
    let fired = state!(args, ModuleState::Leaflet { fx_fired, .. } => fx_fired,
        "LeafletDropBehavior");
    xfer.xfer_bool(fired)
}

/// `EnemyNearUpdate::xfer` version 1 (`EnemyNearUpdate.cpp:125`).
fn enemy_near(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let (near, delay) = state!(args, ModuleState::EnemyNear {
        enemy_near,
        enemy_scan_delay,
    } => (enemy_near, enemy_scan_delay), "EnemyNearUpdate");
    xfer.xfer_unsigned_int(delay)?;
    xfer.xfer_bool(near)
}

/// `FireOCLAfterWeaponCooldownUpdate::xfer` version 1
/// (`FireOCLAfterWeaponCooldownUpdate.cpp:229`): the update module, the
/// upgrade mux, then its own.
fn fire_ocl(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    // The class is an UpgradeMux without MODULEINTERFACE_UPGRADE in its
    // interface mask (FireOCLAfterWeaponCooldownUpdate.h has no
    // getInterfaceMask), so no upgrade ever reaches it and the port keeps
    // no mux: `m_upgradeExecuted` stays false.
    if args.module().upgrade.is_some() {
        upgrade_mux(xfer, args)?;
    } else {
        version(xfer, 1)?;
        let mut executed = false;
        xfer.xfer_bool(&mut executed)?;
    }
    let s = state!(args, ModuleState::FireOclAfterWeaponCooldown(s) => s,
        "FireOCLAfterWeaponCooldownUpdate");
    xfer.xfer_bool(&mut s.valid)?;
    xfer.xfer_unsigned_int(&mut s.consecutive_shots)?;
    xfer.xfer_unsigned_int(&mut s.start_frame)
}

/// `FireWeaponUpdate::xfer` version 2 (`FireWeaponUpdate.cpp:151`): its
/// weapon's `Weapon::xfer` (nothing without one, as `xferSnapshot` of
/// null writes nothing), then `m_initialDelayFrame`. The weapon was made
/// in the primary slot.
fn fire_weapon(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let ModuleXferArgs {
        list,
        ctx,
        object,
        module,
    } = args;
    let ModuleState::FireWeapon {
        weapon,
        initial_delay_frame,
    } = &mut list.objects[*object].modules[*module].state
    else {
        return Err(invalid("a FireWeaponUpdate without its state"));
    };
    if let Some(weapon) = weapon {
        crate::object_xfer::xfer_weapon(xfer, weapon, 0, ctx)?;
    }
    if v >= 2 {
        xfer.xfer_unsigned_int(initial_delay_frame)?;
    }
    Ok(())
}

/// `FlammableUpdate::xfer` version 1 (`FlammableUpdate.cpp:286`).
fn flammable(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    use crate::flammable::FlammabilityStatus as F;
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::Flammable(s) => s, "FlammableUpdate");
    xfer_ordered(xfer, &mut s.status, &[F::Normal, F::Aflame, F::Burned])?;
    xfer.xfer_unsigned_int(&mut s.aflame_end_frame)?;
    xfer.xfer_unsigned_int(&mut s.burned_end_frame)?;
    xfer.xfer_unsigned_int(&mut s.damage_end_frame)?;
    xfer.xfer_real(&mut s.flame_damage_limit)?;
    xfer.xfer_unsigned_int(&mut s.last_flame_damage_dealt)
}

/// `FloatUpdate::xfer` version 1 (`FloatUpdate.cpp:160`). The port does not
/// model the module; `m_enabled` is the constructor's, from the data.
fn float(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let enabled = match data(args)? {
        ModuleData::FloatUpdate(d) => d.enabled,
        _ => return Err(invalid("a FloatUpdate without its data")),
    };
    unkept_bool(xfer, enabled)
}

/// `HijackerUpdate::xfer` version 1 (`HijackerUpdate.cpp:220`).
fn hijacker(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::Hijacker(s) => s, "HijackerUpdate");
    xfer.xfer_object_id(&mut s.target)?;
    xfer_coord(xfer, &mut s.eject_pos)?;
    xfer.xfer_bool(&mut s.update)?;
    xfer.xfer_bool(&mut s.is_in_vehicle)?;
    xfer.xfer_bool(&mut s.was_target_airborne)
}

/// `LifetimeUpdate::xfer` version 1 (`LifetimeUpdate.cpp:116`).
fn lifetime(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let die_frame =
        state!(args, ModuleState::Lifetime { die_frame } => die_frame, "LifetimeUpdate");
    xfer.xfer_unsigned_int(die_frame)
}

/// `MobMemberSlavedUpdate::xfer` version 1
/// (`MobMemberSlavedUpdate.cpp:425`). The port keeps no mob state or
/// squirrelliness: the constructor's `MOB_STATE_NONE` and 0.
fn mob_member_slaved(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::MobMemberSlaved {
        frames_to_wait,
        personal_color,
        is_self_tasking,
        catch_up_crisis_timer,
        slaver,
        primary_victim,
    } = args.state()
    else {
        return Err(invalid("a MobMemberSlavedUpdate without its state"));
    };
    xfer.xfer_object_id(slaver)?;
    xfer.xfer_int(frames_to_wait)?;
    unkept_u32(xfer, 0)?;
    let [red, green, blue] = *personal_color;
    let mut color = RGBColor { red, green, blue };
    xfer.xfer_rgb_color(&mut color)?;
    *personal_color = [color.red, color.green, color.blue];
    xfer.xfer_object_id(primary_victim)?;
    unkept_real(xfer, 0.0)?;
    xfer.xfer_bool(is_self_tasking)?;
    xfer.xfer_unsigned_int(catch_up_crisis_timer)
}

/// `OCLUpdate::xfer` version 1 (`OCLUpdate.cpp:286`).
fn ocl(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::Ocl(s) => s, "OCLUpdate");
    xfer.xfer_unsigned_int(&mut s.next_creation_frame)?;
    xfer.xfer_unsigned_int(&mut s.timer_started_frame)?;
    xfer.xfer_bool(&mut s.is_faction_neutral)?;
    // `m_currentPlayerColor`, an `Int`.
    xfer.xfer_unsigned_int(&mut s.current_player_color)
}

/// `PilotFindVehicleUpdate::xfer` version 1
/// (`PilotFindVehicleUpdate.cpp:200`).
fn pilot_find_vehicle(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let moved = state!(args, ModuleState::PilotFindVehicle { did_move_to_base } => did_move_to_base,
        "PilotFindVehicleUpdate");
    xfer.xfer_bool(moved)
}

/// `PointDefenseLaserUpdate::xfer` version 1
/// (`PointDefenseLaserUpdate.cpp:387`).
fn point_defense_laser(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::PointDefenseLaser {
        best_target,
        in_range,
        next_scan_frames,
        next_shot_available_in_frames,
    } = args.state()
    else {
        return Err(invalid("a PointDefenseLaserUpdate without its state"));
    };
    xfer.xfer_object_id(best_target)?;
    xfer.xfer_bool(in_range)?;
    xfer.xfer_int(next_scan_frames)?;
    xfer.xfer_int(next_shot_available_in_frames)
}

/// `PowerPlantUpdate::xfer` version 1 (`PowerPlantUpdate.cpp:141`).
fn power_plant(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let extended =
        state!(args, ModuleState::PowerPlant { extended } => extended, "PowerPlantUpdate");
    xfer.xfer_bool(extended)
}

/// `ProjectileStreamUpdate::xfer` version 2
/// (`ProjectileStreamUpdate.cpp:233`). The port makes the state the first
/// time a projectile is added; until then it is the constructor's.
fn projectile_stream(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let state = args.state();
    let mut s = match state {
        ModuleState::ProjectileStream(s) => (**s).clone(),
        _ => crate::projectile::ProjectileStream::default(),
    };
    for id in &mut s.projectiles {
        xfer.xfer_object_id(id)?;
    }
    xfer_usize_int(xfer, &mut s.next_free)?;
    xfer_usize_int(xfer, &mut s.first_valid)?;
    xfer.xfer_object_id(&mut s.owner)?;
    if v >= 2 {
        xfer.xfer_object_id(&mut s.target_object)?;
        xfer_coord(xfer, &mut s.target_position)?;
    }
    if xfer.mode() == XferMode::Load {
        if let ModuleState::ProjectileStream(old) = state {
            **old = s;
        } else if s != crate::projectile::ProjectileStream::default() {
            *state = ModuleState::ProjectileStream(Box::new(s));
        }
    }
    Ok(())
}

/// Whether the port has made the stream's state.
fn projectile_stream_extras(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    let state = args.state();
    let mut made = matches!(state, ModuleState::ProjectileStream(_));
    xfer.xfer_bool(&mut made)?;
    if xfer.mode() == XferMode::Load {
        match (made, &*state) {
            (true, ModuleState::ProjectileStream(_)) | (false, ModuleState::Unported) => {}
            (true, _) => *state = ModuleState::ProjectileStream(Box::default()),
            (false, _) => *state = ModuleState::Unported,
        }
    }
    Ok(())
}

/// `ProneUpdate::xfer` version 1 (`ProneUpdate.cpp:137`).
fn prone(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let frames = state!(args, ModuleState::Prone { frames } => frames, "ProneUpdate");
    xfer.xfer_int(frames)
}

/// `RadarUpdate::xfer` version 1 (`RadarUpdate.cpp:141`).
fn radar(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::Radar {
        radar_active,
        extend_done_frame,
        extend_complete,
    } = args.state()
    else {
        return Err(invalid("a RadarUpdate without its state"));
    };
    xfer.xfer_unsigned_int(extend_done_frame)?;
    xfer.xfer_bool(extend_complete)?;
    xfer.xfer_bool(radar_active)
}

/// `RadiusDecalUpdate::xfer` version 1 (`RadiusDecalUpdate.cpp:100`).
/// `RadiusDecal::xferRadiusDecal` writes nothing
/// (`GameClient/RadiusDecal.cpp:168`).
fn radius_decal(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let kill = state!(args, ModuleState::RadiusDecal { kill_when_no_longer_attacking } =>
        kill_when_no_longer_attacking, "RadiusDecalUpdate");
    xfer.xfer_bool(kill)
}

/// `SlavedUpdate::xfer` version 1 (`SlavedUpdate.cpp:769`).
fn slaved(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::Slaved {
        slaver,
        guard_point_offset,
        frames_to_wait,
        repair_state,
        repairing,
    } = args.state()
    else {
        return Err(invalid("a SlavedUpdate without its state"));
    };
    xfer.xfer_object_id(slaver)?;
    xfer_coord(xfer, guard_point_offset)?;
    xfer.xfer_int(frames_to_wait)?;
    xfer.xfer_int(repair_state)?;
    xfer.xfer_bool(repairing)
}

/// `SmartBombTargetHomingUpdate`'s `m_targetReceived` and `m_target`, which
/// retail's `xfer` (`SmartBombTargetHomingUpdate.cpp:129`) leaves out.
fn smart_bomb_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let (received, target) = state!(args, ModuleState::SmartBombTargetHoming {
        target_received,
        target,
    } => (target_received, target), "SmartBombTargetHomingUpdate");
    xfer.xfer_bool(received)?;
    xfer_coord(xfer, target)
}

/// `SpyVisionUpdate::xfer` version 2 (`SpyVisionUpdate.cpp:248`).
fn spy_vision(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(xfer, 2)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::SpyVision(s) => s, "SpyVisionUpdate");
    xfer.xfer_unsigned_int(&mut s.deactivate_frame)?;
    xfer.xfer_bool(&mut s.currently_active)?;
    if v >= 2 {
        xfer.xfer_bool(&mut s.reset_timers_next_update)?;
        xfer.xfer_unsigned_int(&mut s.disabled_until_frame)?;
    }
    Ok(())
}

/// `SpyVisionUpdate`'s upgrade mux, which its `xfer` leaves out. Without
/// it a load forgets that a `NeedsUpgrade` module already fired, and the
/// next upgrade the player completes fires it again: a second activation
/// counts every enemy unit as spied twice, so the vision outlives the
/// first deactivation.
fn spy_vision_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    if args.module().upgrade.is_some() {
        upgrade_mux(xfer, args)?;
    }
    Ok(())
}

/// `StealthDetectorUpdate::xfer` version 1
/// (`StealthDetectorUpdate.cpp:444`).
fn stealth_detector(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let enabled = state!(args, ModuleState::StealthDetector { enabled } => enabled,
        "StealthDetectorUpdate");
    xfer.xfer_bool(enabled)
}

/// `StickyBombUpdate::xfer` version 1 (`StickyBombUpdate.cpp:304`).
fn sticky_bomb(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let ModuleState::StickyBomb {
        target,
        die_frame,
        next_ping_frame,
    } = args.state()
    else {
        return Err(invalid("a StickyBombUpdate without its state"));
    };
    xfer.xfer_object_id(target)?;
    xfer.xfer_unsigned_int(die_frame)?;
    xfer.xfer_unsigned_int(next_ping_frame)
}

/// `CountermeasuresBehavior::xfer` version 2
/// (`Behavior/CountermeasuresBehavior.cpp`): the update module, the
/// upgrade mux, then its flares and counts.
fn countermeasures(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 2)?;
    update_module(xfer, args)?;
    upgrade_mux(xfer, args)?;
    // Retail tests its current version, so always.
    let s = state!(args, ModuleState::Countermeasures(s) => s, "CountermeasuresBehavior");
    if xfer.mode() == XferMode::Load {
        // Retail loads into the constructor's empty vector.
        s.flares.clear();
    }
    xfer.xfer_stl_object_id_vector(&mut s.flares)?;
    xfer.xfer_unsigned_int(&mut s.available)?;
    xfer.xfer_unsigned_int(&mut s.active)?;
    xfer.xfer_unsigned_int(&mut s.diverted_missiles)?;
    xfer.xfer_unsigned_int(&mut s.incoming_missiles)?;
    xfer.xfer_unsigned_int(&mut s.reaction_frame)?;
    xfer.xfer_unsigned_int(&mut s.next_volley_frame)
}

/// `m_reloadFrame`, which retail's `xfer` leaves out.
fn countermeasures_extras(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    let s = state!(args, ModuleState::Countermeasures(s) => s, "CountermeasuresBehavior");
    xfer.xfer_unsigned_int(&mut s.reload_frame)
}
