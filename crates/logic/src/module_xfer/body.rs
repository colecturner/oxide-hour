// Based on EA's ActiveBody.cpp, StructureBody.cpp, HighlanderBody.cpp,
// ImmortalBody.cpp, HiveStructureBody.cpp, UndeadBody.cpp, InactiveBody.cpp
// and Damage.cpp (DamageInfo::xfer and its parts); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The body module classes' `xfer`s (`Source/GameLogic/Object/Body/`).
use super::{body_module, ModuleXfer, ModuleXferArgs};
use crate::body::ActiveBody;
use crate::module::ModuleState;
use crate::object_xfer::{invalid, version, xfer_bit_names_u32, xfer_enum};
use iron_dunes_core::xfer::{Coord3D, Xfer, XferMode};
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::thing::ARMOR_SET_NAMES;
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"ActiveBody" => ModuleXfer::with_extras(active_body_class, active_body_extras),
        b"HighlanderBody" | b"ImmortalBody" => {
            ModuleXfer::with_extras(derived_active_body, active_body_extras)
        }
        b"StructureBody" => ModuleXfer::with_extras(structure_body, active_body_extras),
        b"HiveStructureBody" => ModuleXfer::with_extras(hive_structure_body, active_body_extras),
        b"UndeadBody" => ModuleXfer::with_extras(undead_body, active_body_extras),
        b"InactiveBody" => ModuleXfer::with_extras(inactive_body, inactive_body_extras),
        _ => return None,
    })
}

/// `DAMAGE_UNRESISTABLE`, `DamageInfoInput`'s `m_damageFXOverride` until a
/// weapon overrides it.
const DAMAGE_UNRESISTABLE: u32 = 11;

fn active_body_state<'a>(args: &'a mut ModuleXferArgs<'_, '_>) -> io::Result<&'a mut ActiveBody> {
    match args.state() {
        ModuleState::ActiveBody(body) => Ok(body),
        _ => Err(invalid("an active body module without its state")),
    }
}

/// `ActiveBody::xfer` version 1 (`Body/ActiveBody.cpp:1533-1643`).
///
/// The port keeps of `m_lastDamageInfo` (`DamageInfo::xfer`,
/// `System/Damage.cpp:99-197`) only the source, its template and player
/// and the damage type; the rest is written as `DamageInfoInput`'s and
/// `DamageInfoOutput`'s constructors leave it. `m_nextDamageFXTime` and
/// `m_lastDamageFXDone` belong to the damage FX, which the port does not
/// play: the constructor's 0 and -1. The particle systems are the
/// client's: none.
fn active_body(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let loading = xfer.mode() == XferMode::Load;
    let template_name = {
        let body = active_body_state(args)?;
        body.last_damage_source_template
    }
    .map(|t| args.ctx.things.templates[t].name.clone())
    .unwrap_or_default();
    let body = active_body_state(args)?;
    body_module(xfer, &mut body.damage_scalar)?;
    xfer.xfer_real(&mut body.current_health)?;
    xfer.xfer_real(&mut body.current_subdual_damage)?;
    xfer.xfer_real(&mut body.prev_health)?;
    xfer.xfer_real(&mut body.max_health)?;
    xfer.xfer_real(&mut body.initial_health)?;
    let mut damage_state = u32::from(body.damage_state);
    xfer.xfer_unsigned_int(&mut damage_state)?;
    body.damage_state =
        u8::try_from(damage_state).map_err(|_| invalid("a body damage state out of range"))?;
    // `m_nextDamageFXTime` and `m_lastDamageFXDone`: no damage FX.
    let mut next_damage_fx_time = 0u32;
    xfer.xfer_unsigned_int(&mut next_damage_fx_time)?;
    let mut last_damage_fx_done = u32::MAX;
    xfer.xfer_unsigned_int(&mut last_damage_fx_done)?;

    // m_lastDamageInfo: DamageInfo::xfer version 1.
    version(xfer, 1)?;
    // DamageInfoInput::xfer version 3.
    version(xfer, 3)?;
    xfer.xfer_object_id(&mut body.last_damage_source)?;
    let mut player_mask: u16 = body
        .last_damage_source_player
        .map_or(0, |p| 1u16.checked_shl(p as u32).unwrap_or(0));
    xfer.xfer_unsigned_short(&mut player_mask)?;
    xfer_enum(xfer, &mut body.last_damage_type)?;
    if body.last_damage_type >= DAMAGE_TYPE_NAMES.len() {
        return Err(invalid("a last damage type out of range"));
    }
    let mut damage_fx_override = DAMAGE_UNRESISTABLE;
    xfer.xfer_unsigned_int(&mut damage_fx_override)?;
    let mut death_type = 0u32; // DEATH_NORMAL
    xfer.xfer_unsigned_int(&mut death_type)?;
    let mut amount = 0.0;
    xfer.xfer_real(&mut amount)?;
    let mut kill = false;
    xfer.xfer_bool(&mut kill)?;
    let mut status_type = 0u32; // OBJECT_STATUS_NONE
    xfer.xfer_unsigned_int(&mut status_type)?;
    let mut shock_wave_vector = Coord3D::default();
    xfer.xfer_coord3d(&mut shock_wave_vector)?;
    for mut shock_wave in [0.0f32; 3] {
        xfer.xfer_real(&mut shock_wave)?;
    }
    let mut name = template_name;
    xfer.xfer_ascii_string(&mut name)?;
    // DamageInfoOutput::xfer version 1.
    version(xfer, 1)?;
    let mut actual_damage_dealt = 0.0;
    xfer.xfer_real(&mut actual_damage_dealt)?;
    let mut actual_damage_clipped = 0.0;
    xfer.xfer_real(&mut actual_damage_clipped)?;
    let mut no_effect = false;
    xfer.xfer_bool(&mut no_effect)?;

    xfer.xfer_unsigned_int(&mut body.last_damage_timestamp)?;
    xfer.xfer_unsigned_int(&mut body.last_healing_timestamp)?;
    xfer.xfer_bool(&mut body.front_crushed)?;
    xfer.xfer_bool(&mut body.back_crushed)?;
    xfer.xfer_bool(&mut body.last_damage_cleared)?;
    xfer.xfer_bool(&mut body.indestructible)?;
    let mut particle_system_count = 0u16;
    xfer.xfer_unsigned_short(&mut particle_system_count)?;
    // The client's particle system IDs: read past them.
    for _ in 0..particle_system_count {
        let mut id = 0u32;
        xfer.xfer_unsigned_int(&mut id)?;
    }
    xfer_bit_names_u32(xfer, &mut body.armor_set_flags, &ARMOR_SET_NAMES)?;
    if loading {
        let template = if name.is_empty() {
            None
        } else {
            Some(args.ctx.things.find_index(&name).ok_or_else(|| {
                invalid(format!(
                    "ActiveBody::xfer - unknown source template {}",
                    String::from_utf8_lossy(&name)
                ))
            })?)
        };
        let body = active_body_state(args)?;
        body.last_damage_source_template = template;
        body.last_damage_source_player =
            (player_mask != 0).then(|| player_mask.trailing_zeros() as usize);
    }
    Ok(())
}

/// `ActiveBody` as a class of its own: only its layout.
fn active_body_class(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    active_body(xfer, args)
}

/// `HighlanderBody::xfer` (`Body/HighlanderBody.cpp:79-90`) and
/// `ImmortalBody::xfer` (`Body/ImmortalBody.cpp:84-95`), version 1: the
/// active body alone.
fn derived_active_body(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    active_body(xfer, args)
}

/// `StructureBody::xfer` version 1 (`Body/StructureBody.cpp:83-97`): the
/// active body, then `m_constructorObjectID`, which nothing in retail
/// sets (`setConstructorObject` has no caller): `INVALID_ID`.
fn structure_body(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    active_body(xfer, args)?;
    let mut constructor = crate::object::INVALID_ID;
    xfer.xfer_object_id(&mut constructor)
}

/// `HiveStructureBody::xfer` version 1
/// (`Body/HiveStructureBody.cpp:153-162`): the structure body.
fn hive_structure_body(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    structure_body(xfer, args)
}

/// `UndeadBody::xfer` version 1 (`Body/UndeadBody.cpp:163-176`): the
/// active body, then `m_isSecondLife`.
fn undead_body(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    active_body(xfer, args)?;
    xfer.xfer_bool(&mut active_body_state(args)?.is_second_life)
}

/// The last damage's source template and player by index (retail names
/// the template, which finds only its final override, and keeps the
/// player as a mask), and `UndeadBody`'s second life on the others.
fn active_body_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let body = active_body_state(args)?;
    for value in [
        &mut body.last_damage_source_template,
        &mut body.last_damage_source_player,
    ] {
        let mut v = value.map_or(-1, |v| v as i32);
        xfer.xfer_int(&mut v)?;
        *value = usize::try_from(v).ok();
    }
    // `m_isSecondLife` is `UndeadBody`'s alone; the port keeps it on
    // every active body.
    xfer.xfer_bool(&mut body.is_second_life)
}

/// `InactiveBody::xfer` version 1 (`Body/InactiveBody.cpp:181-192`): the
/// body module alone. Its `m_damageScalar` is the constructor's 1, as no
/// one scales an inactive body's damage in the port; a load ignores it.
fn inactive_body(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    if !matches!(args.state(), ModuleState::InactiveBody { .. }) {
        return Err(invalid("an inactive body module without its state"));
    }
    let mut damage_scalar = 1.0;
    body_module(xfer, &mut damage_scalar)
}

/// `InactiveBody::m_dieCalled`, which retail does not save.
fn inactive_body_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let ModuleState::InactiveBody { die_called } = args.state() else {
        return Err(invalid("an inactive body module without its state"));
    };
    xfer.xfer_bool(die_called)
}
