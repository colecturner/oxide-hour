// Based on EA's DieModule.h, FXListDie.h, CrushDie.h, DamDie.cpp and .h,
// CreateCrateDie.cpp and .h, CreateObjectDie.cpp and .h, EjectPilotDie.cpp
// and .h, SpecialPowerCompletionDie.h, RebuildHoleExposeDie.cpp and .h,
// UpgradeDie.h, InstantDeathBehavior.cpp and .h, SlowDeathBehavior.cpp and
// .h, JetSlowDeathBehavior.cpp and .h, HelicopterSlowDeathUpdate.cpp and .h,
// BattleBusSlowDeathBehavior.cpp and .h and NeutronMissileSlowDeathUpdate.cpp
// and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Die module data: what happens when an object dies.
use super::{
    die_field, die_mux_field, particle_system, upgrade_mux_field, DieModuleData, DieMuxData,
    ModuleRefs, UpgradeMuxData,
};
use crate::fields::{
    parse_acceleration_real, parse_angle_real, parse_angular_velocity_real, parse_coord3d,
    parse_duration_real, parse_duration_unsigned_int, parse_velocity_real, Coord3D,
};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_formats::ini::{Ini, IniResult, SEPS};

/// `INI::parseAudioEventRTS`: `NoSound` (any case) leaves the event's name
/// as it was. The audio lookup it then makes keys nothing.
pub(crate) fn audio_event(ini: &mut Ini<'_>, event: &mut Vec<u8>) -> IniResult<()> {
    let token = ini.token(SEPS)?;
    if !token.eq_ignore_ascii_case(b"NoSound") {
        *event = token.to_vec();
    }
    Ok(())
}

/// `FXListDieModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct FxListDieModuleData {
    pub die: DieModuleData,
    pub default_death_fx: Option<NameKey>,
    pub upgrade_mux: UpgradeMuxData,
    pub orient_to_object: bool,
    /// True by default: "should default to FALSE but only ONE case sets it
    /// false out of 847".
    pub initially_active: bool,
}

impl Default for FxListDieModuleData {
    fn default() -> Self {
        Self {
            die: DieModuleData::default(),
            default_death_fx: None,
            upgrade_mux: UpgradeMuxData::default(),
            orient_to_object: true,
            initially_active: true,
        }
    }
}

/// `FXListDieModuleData`: `DieModuleData`'s tables, its own, then
/// `UpgradeMuxData`'s.
pub(crate) fn fx_list_die_field(
    ini: &mut Ini<'_>,
    data: &mut FxListDieModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if die_field(ini, &mut data.die, refs, field)? {
        return Ok(true);
    }
    match field {
        b"StartsActive" => data.initially_active = ini.parse_bool()?,
        b"DeathFX" => data.default_death_fx = refs.fx_list(ini)?,
        b"OrientToObject" => data.orient_to_object = ini.parse_bool()?,
        _ => return upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field),
    }
    Ok(true)
}

/// `CrushDieModuleData`, its sounds and percentages indexed by
/// `TOTAL_CRUSH`, `BACK_END_CRUSH` and `FRONT_END_CRUSH`.
#[derive(Debug, Clone, PartialEq)]
pub struct CrushDieModuleData {
    pub die: DieModuleData,
    pub crush_sounds: [Vec<u8>; 3],
    pub crush_sound_percent: [i32; 3],
}

impl Default for CrushDieModuleData {
    fn default() -> Self {
        Self {
            die: DieModuleData::default(),
            crush_sounds: Default::default(),
            crush_sound_percent: [100; 3],
        }
    }
}

/// `CrushDieModuleData`: `DieModuleData`'s tables, then its own.
pub(crate) fn crush_die_field(
    ini: &mut Ini<'_>,
    data: &mut CrushDieModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if die_field(ini, &mut data.die, refs, field)? {
        return Ok(true);
    }
    match field {
        b"TotalCrushSound" => audio_event(ini, &mut data.crush_sounds[0])?,
        b"BackEndCrushSound" => audio_event(ini, &mut data.crush_sounds[1])?,
        b"FrontEndCrushSound" => audio_event(ini, &mut data.crush_sounds[2])?,
        b"TotalCrushSoundPercent" => data.crush_sound_percent[0] = ini.parse_int()?,
        b"BackEndCrushSoundPercent" => data.crush_sound_percent[1] = ini.parse_int()?,
        b"FrontEndCrushSoundPercent" => data.crush_sound_percent[2] = ini.parse_int()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `CreateCrateDieModuleData`: crate names, resolved when the object dies.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CreateCrateDieModuleData {
    pub die: DieModuleData,
    pub crate_names: Vec<Vec<u8>>,
}

/// `CreateCrateDieModuleData`: `DieModuleData`'s tables, then `CrateData`,
/// which adds one name per line.
pub(crate) fn create_crate_die_field(
    ini: &mut Ini<'_>,
    data: &mut CreateCrateDieModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if die_field(ini, &mut data.die, refs, field)? {
        return Ok(true);
    }
    match field {
        b"CrateData" => data.crate_names.push(ini.owned_token()?),
        _ => return Ok(false),
    }
    Ok(true)
}

/// `CreateObjectDieModuleData`. The community tree adds
/// `TransferSelection`, which retail data does not use; the port follows
/// EA's table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CreateObjectDieModuleData {
    pub die: DieModuleData,
    pub ocl: Option<NameKey>,
    pub transfer_previous_health: bool,
}

/// `CreateObjectDieModuleData`: `DieModuleData`'s tables, then its own.
pub(crate) fn create_object_die_field(
    ini: &mut Ini<'_>,
    data: &mut CreateObjectDieModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if die_field(ini, &mut data.die, refs, field)? {
        return Ok(true);
    }
    match field {
        b"CreationList" => data.ocl = refs.ocl(ini)?,
        b"TransferPreviousHealth" => data.transfer_previous_health = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `EjectPilotDieModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EjectPilotDieModuleData {
    pub die: DieModuleData,
    pub ocl_in_air: Option<NameKey>,
    pub ocl_on_ground: Option<NameKey>,
    /// Frames.
    pub invulnerable_time: u32,
}

/// `EjectPilotDieModuleData`: `DieModuleData`'s tables, then its own.
pub(crate) fn eject_pilot_die_field(
    ini: &mut Ini<'_>,
    data: &mut EjectPilotDieModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if die_field(ini, &mut data.die, refs, field)? {
        return Ok(true);
    }
    match field {
        b"AirCreationList" => data.ocl_in_air = refs.ocl(ini)?,
        b"GroundCreationList" => data.ocl_on_ground = refs.ocl(ini)?,
        b"InvulnerableTime" => data.invulnerable_time = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `SpecialPowerCompletionDieModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpecialPowerCompletionDieModuleData {
    pub die: DieModuleData,
    /// The name of the special power found, if any.
    pub special_power: Option<Vec<u8>>,
}

/// `SpecialPowerCompletionDieModuleData`: `DieModuleData`'s tables, then
/// `SpecialPowerTemplate`, looked up by exact name (`INI::
/// parseSpecialPowerTemplate`); a name not found is nothing.
pub(crate) fn special_power_completion_die_field(
    ini: &mut Ini<'_>,
    data: &mut SpecialPowerCompletionDieModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if die_field(ini, &mut data.die, refs, field)? {
        return Ok(true);
    }
    match field {
        b"SpecialPowerTemplate" => {
            let name = ini.token(SEPS)?;
            data.special_power = refs
                .special_powers
                .find(name)
                .map(|power| power.name.clone());
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `RebuildHoleExposeDieModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct RebuildHoleExposeDieModuleData {
    pub die: DieModuleData,
    pub hole_name: Vec<u8>,
    pub hole_max_health: f32,
    pub transfer_attackers: bool,
}

impl Default for RebuildHoleExposeDieModuleData {
    fn default() -> Self {
        Self {
            die: DieModuleData::default(),
            hole_name: Vec::new(),
            hole_max_health: 0.0,
            transfer_attackers: true,
        }
    }
}

/// `RebuildHoleExposeDieModuleData`: `DieModuleData`'s tables, then its
/// own.
pub(crate) fn rebuild_hole_expose_die_field(
    ini: &mut Ini<'_>,
    data: &mut RebuildHoleExposeDieModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if die_field(ini, &mut data.die, refs, field)? {
        return Ok(true);
    }
    match field {
        b"HoleName" => data.hole_name = ini.ascii_string(),
        b"HoleMaxHealth" => data.hole_max_health = ini.parse_real()?,
        b"TransferAttackers" => data.transfer_attackers = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `UpgradeDieModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpgradeDieModuleData {
    pub die: DieModuleData,
    pub upgrade_name: Vec<u8>,
}

/// `UpgradeDieModuleData`: `DieModuleData`'s tables, then its own.
pub(crate) fn upgrade_die_field(
    ini: &mut Ini<'_>,
    data: &mut UpgradeDieModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if die_field(ini, &mut data.die, refs, field)? {
        return Ok(true);
    }
    match field {
        b"UpgradeToRemove" => data.upgrade_name = ini.ascii_string(),
        _ => return Ok(false),
    }
    Ok(true)
}

/// Which store an effect list looks names up in.
#[derive(Clone, Copy)]
enum Effect {
    Fx,
    Ocl,
    Weapon,
}

/// The `FX`, `OCL` and `Weapon` fields of `InstantDeathBehavior` and
/// `SlowDeathBehavior`: one or more names, each looked up (and keyed
/// unless `None`) and added even when not found. Returns whether any was
/// found.
fn effects(
    ini: &mut Ini<'_>,
    refs: &mut ModuleRefs<'_>,
    effect: Effect,
    list: &mut Vec<Option<NameKey>>,
) -> IniResult<bool> {
    let mut any = false;
    let mut token = Some(ini.owned_token()?);
    while let Some(name) = token {
        let found = match effect {
            Effect::Fx => refs.fx_lists.find(&name, refs.name_keys),
            Effect::Ocl => refs.ocls.find(&name, refs.name_keys),
            Effect::Weapon => refs.weapons.find(&name, refs.name_keys),
        };
        any |= found.is_some();
        list.push(found);
        token = ini.token_or_none(SEPS).map(<[u8]>::to_vec);
    }
    Ok(any)
}

/// `InstantDeathBehaviorModuleData`: one of each list is picked at random
/// when the object dies.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InstantDeathBehaviorModuleData {
    pub die: DieModuleData,
    pub fx: Vec<Option<NameKey>>,
    pub ocls: Vec<Option<NameKey>>,
    pub weapons: Vec<Option<NameKey>>,
}

/// `InstantDeathBehaviorModuleData`: `DieModuleData`'s tables, then its
/// own.
pub(crate) fn instant_death_field(
    ini: &mut Ini<'_>,
    data: &mut InstantDeathBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if die_field(ini, &mut data.die, refs, field)? {
        return Ok(true);
    }
    match field {
        b"FX" => effects(ini, refs, Effect::Fx, &mut data.fx)?,
        b"OCL" => effects(ini, refs, Effect::Ocl, &mut data.ocls)?,
        b"Weapon" => effects(ini, refs, Effect::Weapon, &mut data.weapons)?,
        _ => return Ok(false),
    };
    Ok(true)
}

/// `TheSlowDeathPhaseNames`.
pub const SLOW_DEATH_PHASE_NAMES: [&str; 3] = ["INITIAL", "MIDPOINT", "FINAL"];

/// `SlowDeathBehaviorModuleData::HAS_FX` and the other
/// `m_maskOfLoadedEffects` bits.
pub const HAS_FX: u8 = 1;
pub const HAS_OCL: u8 = 2;
pub const HAS_WEAPON: u8 = 4;

/// `SlowDeathBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct SlowDeathBehaviorModuleData {
    pub die_mux: DieMuxData,
    /// Per frame.
    pub sink_rate: f32,
    pub probability_modifier: i32,
    pub modifier_bonus_per_overkill_percent: f32,
    /// Frames.
    pub sink_delay: u32,
    pub sink_delay_variance: u32,
    pub destruction_altitude: f32,
    pub destruction_delay: u32,
    pub destruction_delay_variance: u32,
    /// One list per [`SLOW_DEATH_PHASE_NAMES`].
    pub fx: [Vec<Option<NameKey>>; 3],
    pub ocls: [Vec<Option<NameKey>>; 3],
    pub weapons: [Vec<Option<NameKey>>; 3],
    pub fling_force: f32,
    pub fling_force_variance: f32,
    pub fling_pitch: f32,
    pub fling_pitch_variance: f32,
    /// [`HAS_FX`], [`HAS_OCL`] and [`HAS_WEAPON`], set when a list gains a
    /// name that was found.
    pub mask_of_loaded_effects: u8,
}

impl Default for SlowDeathBehaviorModuleData {
    fn default() -> Self {
        Self {
            die_mux: DieMuxData::default(),
            sink_rate: 0.0,
            probability_modifier: 10,
            modifier_bonus_per_overkill_percent: 0.0,
            sink_delay: 0,
            sink_delay_variance: 0,
            destruction_altitude: -10.0,
            destruction_delay: 0,
            destruction_delay_variance: 0,
            fx: Default::default(),
            ocls: Default::default(),
            weapons: Default::default(),
            fling_force: 0.0,
            fling_force_variance: 0.0,
            fling_pitch: 0.0,
            fling_pitch_variance: 0.0,
            mask_of_loaded_effects: 0,
        }
    }
}

/// `SlowDeathBehaviorModuleData`: `UpdateModuleData`'s (empty) table, its
/// own, then `DieMuxData`'s. `FX`, `OCL` and `Weapon` name a phase (any
/// case; anything else is invalid data) before their lists.
pub(crate) fn slow_death_field(
    ini: &mut Ini<'_>,
    data: &mut SlowDeathBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    let effect = match field {
        b"FX" => Some((Effect::Fx, HAS_FX)),
        b"OCL" => Some((Effect::Ocl, HAS_OCL)),
        b"Weapon" => Some((Effect::Weapon, HAS_WEAPON)),
        _ => None,
    };
    if let Some((effect, bit)) = effect {
        let phase = ini.parse_index_list(&SLOW_DEATH_PHASE_NAMES)?;
        let list = match effect {
            Effect::Fx => &mut data.fx[phase],
            Effect::Ocl => &mut data.ocls[phase],
            Effect::Weapon => &mut data.weapons[phase],
        };
        if effects(ini, refs, effect, list)? {
            data.mask_of_loaded_effects |= bit;
        }
        return Ok(true);
    }
    match field {
        b"SinkRate" => data.sink_rate = parse_velocity_real(ini)?,
        b"ProbabilityModifier" => data.probability_modifier = ini.parse_int()?,
        b"ModifierBonusPerOverkillPercent" => {
            data.modifier_bonus_per_overkill_percent = ini.parse_percent_to_real()?
        }
        b"SinkDelay" => data.sink_delay = parse_duration_unsigned_int(ini)?,
        b"SinkDelayVariance" => data.sink_delay_variance = parse_duration_unsigned_int(ini)?,
        b"DestructionDelay" => data.destruction_delay = parse_duration_unsigned_int(ini)?,
        b"DestructionDelayVariance" => {
            data.destruction_delay_variance = parse_duration_unsigned_int(ini)?
        }
        b"DestructionAltitude" => data.destruction_altitude = ini.parse_real()?,
        b"FlingForce" => data.fling_force = ini.parse_real()?,
        b"FlingForceVariance" => data.fling_force_variance = ini.parse_real()?,
        b"FlingPitch" => data.fling_pitch = parse_angle_real(ini)?,
        b"FlingPitchVariance" => data.fling_pitch_variance = parse_angle_real(ini)?,
        _ => return die_mux_field(ini, &mut data.die_mux, field),
    }
    Ok(true)
}

/// `JetSlowDeathBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct JetSlowDeathBehaviorModuleData {
    pub slow_death: SlowDeathBehaviorModuleData,
    pub fx_on_ground_death: Option<NameKey>,
    pub ocl_on_ground_death: Option<NameKey>,
    pub fx_initial_death: Option<NameKey>,
    pub ocl_initial_death: Option<NameKey>,
    /// Frames.
    pub delay_secondary_from_initial_death: u32,
    pub fx_secondary: Option<NameKey>,
    pub ocl_secondary: Option<NameKey>,
    pub fx_hit_ground: Option<NameKey>,
    pub ocl_hit_ground: Option<NameKey>,
    pub delay_final_blow_up_from_hit_ground: u32,
    pub fx_final_blow_up: Option<NameKey>,
    pub ocl_final_blow_up: Option<NameKey>,
    /// Read as plain numbers (the original's to-do notes they should be
    /// angular velocities).
    pub roll_rate: f32,
    pub roll_rate_delta: f32,
    pub pitch_rate: f32,
    pub fall_how_fast: f32,
    pub death_loop_sound: Vec<u8>,
}

impl Default for JetSlowDeathBehaviorModuleData {
    fn default() -> Self {
        Self {
            slow_death: SlowDeathBehaviorModuleData::default(),
            fx_on_ground_death: None,
            ocl_on_ground_death: None,
            fx_initial_death: None,
            ocl_initial_death: None,
            delay_secondary_from_initial_death: 0,
            fx_secondary: None,
            ocl_secondary: None,
            fx_hit_ground: None,
            ocl_hit_ground: None,
            delay_final_blow_up_from_hit_ground: 0,
            fx_final_blow_up: None,
            ocl_final_blow_up: None,
            roll_rate: 0.0,
            roll_rate_delta: 1.0,
            pitch_rate: 0.0,
            fall_how_fast: 0.0,
            death_loop_sound: Vec::new(),
        }
    }
}

/// `JetSlowDeathBehaviorModuleData`: `SlowDeathBehaviorModuleData`'s
/// tables, then its own.
pub(crate) fn jet_slow_death_field(
    ini: &mut Ini<'_>,
    data: &mut JetSlowDeathBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if slow_death_field(ini, &mut data.slow_death, refs, field)? {
        return Ok(true);
    }
    match field {
        b"FXOnGroundDeath" => data.fx_on_ground_death = refs.fx_list(ini)?,
        b"OCLOnGroundDeath" => data.ocl_on_ground_death = refs.ocl(ini)?,
        b"FXInitialDeath" => data.fx_initial_death = refs.fx_list(ini)?,
        b"OCLInitialDeath" => data.ocl_initial_death = refs.ocl(ini)?,
        b"DelaySecondaryFromInitialDeath" => {
            data.delay_secondary_from_initial_death = parse_duration_unsigned_int(ini)?
        }
        b"FXSecondary" => data.fx_secondary = refs.fx_list(ini)?,
        b"OCLSecondary" => data.ocl_secondary = refs.ocl(ini)?,
        b"FXHitGround" => data.fx_hit_ground = refs.fx_list(ini)?,
        b"OCLHitGround" => data.ocl_hit_ground = refs.ocl(ini)?,
        b"DelayFinalBlowUpFromHitGround" => {
            data.delay_final_blow_up_from_hit_ground = parse_duration_unsigned_int(ini)?
        }
        b"FXFinalBlowUp" => data.fx_final_blow_up = refs.fx_list(ini)?,
        b"OCLFinalBlowUp" => data.ocl_final_blow_up = refs.ocl(ini)?,
        b"DeathLoopSound" => audio_event(ini, &mut data.death_loop_sound)?,
        b"RollRate" => data.roll_rate = ini.parse_real()?,
        b"RollRateDelta" => data.roll_rate_delta = ini.parse_percent_to_real()?,
        b"PitchRate" => data.pitch_rate = ini.parse_real()?,
        b"FallHowFast" => data.fall_how_fast = ini.parse_percent_to_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `HelicopterSlowDeathBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct HelicopterSlowDeathBehaviorModuleData {
    pub slow_death: SlowDeathBehaviorModuleData,
    /// Radians per frame.
    pub spiral_orbit_turn_rate: f32,
    /// Per frame.
    pub spiral_orbit_forward_speed: f32,
    pub spiral_orbit_forward_speed_damping: f32,
    pub min_self_spin: f32,
    pub max_self_spin: f32,
    /// Frames.
    pub self_spin_update_delay: f32,
    pub self_spin_update_amount: f32,
    pub fall_how_fast: f32,
    pub min_blade_fly_off_delay: f32,
    pub max_blade_fly_off_delay: f32,
    /// A particle system name, kept as written.
    pub attach_particle_system: Vec<u8>,
    pub attach_particle_bone: Vec<u8>,
    pub attach_particle_loc: Coord3D,
    pub blade_object_name: Vec<u8>,
    pub blade_bone: Vec<u8>,
    pub ocl_eject_pilot: Option<NameKey>,
    pub fx_blade: Option<NameKey>,
    pub ocl_blade: Option<NameKey>,
    pub fx_hit_ground: Option<NameKey>,
    pub ocl_hit_ground: Option<NameKey>,
    pub fx_final_blow_up: Option<NameKey>,
    pub ocl_final_blow_up: Option<NameKey>,
    pub delay_from_ground_to_final_death: f32,
    pub final_rubble_object: Vec<u8>,
    /// Per frame squared.
    pub max_braking: f32,
    pub death_sound: Vec<u8>,
}

impl Default for HelicopterSlowDeathBehaviorModuleData {
    fn default() -> Self {
        Self {
            slow_death: SlowDeathBehaviorModuleData::default(),
            spiral_orbit_turn_rate: 0.0,
            spiral_orbit_forward_speed: 0.0,
            spiral_orbit_forward_speed_damping: 1.0,
            min_self_spin: 0.0,
            max_self_spin: 0.0,
            self_spin_update_delay: 0.0,
            self_spin_update_amount: 0.0,
            fall_how_fast: 0.0,
            min_blade_fly_off_delay: 0.0,
            max_blade_fly_off_delay: 0.0,
            attach_particle_system: Vec::new(),
            attach_particle_bone: Vec::new(),
            attach_particle_loc: Coord3D::default(),
            blade_object_name: Vec::new(),
            blade_bone: Vec::new(),
            ocl_eject_pilot: None,
            fx_blade: None,
            ocl_blade: None,
            fx_hit_ground: None,
            ocl_hit_ground: None,
            fx_final_blow_up: None,
            ocl_final_blow_up: None,
            delay_from_ground_to_final_death: 0.0,
            final_rubble_object: Vec::new(),
            max_braking: 99999.0,
            death_sound: Vec::new(),
        }
    }
}

/// `HelicopterSlowDeathBehaviorModuleData`: `SlowDeathBehaviorModuleData`'s
/// tables, then its own.
pub(crate) fn helicopter_slow_death_field(
    ini: &mut Ini<'_>,
    data: &mut HelicopterSlowDeathBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if slow_death_field(ini, &mut data.slow_death, refs, field)? {
        return Ok(true);
    }
    match field {
        b"SpiralOrbitTurnRate" => data.spiral_orbit_turn_rate = parse_angular_velocity_real(ini)?,
        b"SpiralOrbitForwardSpeed" => data.spiral_orbit_forward_speed = parse_velocity_real(ini)?,
        b"SpiralOrbitForwardSpeedDamping" => {
            data.spiral_orbit_forward_speed_damping = ini.parse_real()?
        }
        b"MinSelfSpin" => data.min_self_spin = parse_angular_velocity_real(ini)?,
        b"MaxSelfSpin" => data.max_self_spin = parse_angular_velocity_real(ini)?,
        b"SelfSpinUpdateDelay" => data.self_spin_update_delay = parse_duration_real(ini)?,
        b"SelfSpinUpdateAmount" => data.self_spin_update_amount = parse_angle_real(ini)?,
        b"FallHowFast" => data.fall_how_fast = ini.parse_percent_to_real()?,
        b"MinBladeFlyOffDelay" => data.min_blade_fly_off_delay = parse_duration_real(ini)?,
        b"MaxBladeFlyOffDelay" => data.max_blade_fly_off_delay = parse_duration_real(ini)?,
        b"AttachParticle" => data.attach_particle_system = particle_system(ini)?,
        b"AttachParticleBone" => data.attach_particle_bone = ini.ascii_string(),
        b"AttachParticleLoc" => data.attach_particle_loc = parse_coord3d(ini)?,
        b"BladeObjectName" => data.blade_object_name = ini.ascii_string(),
        b"BladeBoneName" => data.blade_bone = ini.ascii_string(),
        b"OCLEjectPilot" => data.ocl_eject_pilot = refs.ocl(ini)?,
        b"FXBlade" => data.fx_blade = refs.fx_list(ini)?,
        b"OCLBlade" => data.ocl_blade = refs.ocl(ini)?,
        b"FXHitGround" => data.fx_hit_ground = refs.fx_list(ini)?,
        b"OCLHitGround" => data.ocl_hit_ground = refs.ocl(ini)?,
        b"FXFinalBlowUp" => data.fx_final_blow_up = refs.fx_list(ini)?,
        b"OCLFinalBlowUp" => data.ocl_final_blow_up = refs.ocl(ini)?,
        b"DelayFromGroundToFinalDeath" => {
            data.delay_from_ground_to_final_death = parse_duration_real(ini)?
        }
        b"FinalRubbleObject" => data.final_rubble_object = ini.ascii_string(),
        b"SoundDeathLoop" => audio_event(ini, &mut data.death_sound)?,
        b"MaxBraking" => data.max_braking = parse_acceleration_real(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `BattleBusSlowDeathBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct BattleBusSlowDeathBehaviorModuleData {
    pub slow_death: SlowDeathBehaviorModuleData,
    pub fx_start_undeath: Option<NameKey>,
    pub ocl_start_undeath: Option<NameKey>,
    pub fx_hit_ground: Option<NameKey>,
    pub ocl_hit_ground: Option<NameKey>,
    pub throw_force: f32,
    pub percent_damage_to_passengers: f32,
    /// Frames.
    pub empty_hulk_destruction_delay: u32,
}

impl Default for BattleBusSlowDeathBehaviorModuleData {
    fn default() -> Self {
        Self {
            slow_death: SlowDeathBehaviorModuleData::default(),
            fx_start_undeath: None,
            ocl_start_undeath: None,
            fx_hit_ground: None,
            ocl_hit_ground: None,
            throw_force: 1.0,
            percent_damage_to_passengers: 0.0,
            empty_hulk_destruction_delay: 0,
        }
    }
}

/// `BattleBusSlowDeathBehaviorModuleData`: `SlowDeathBehaviorModuleData`'s
/// tables, then its own.
pub(crate) fn battle_bus_slow_death_field(
    ini: &mut Ini<'_>,
    data: &mut BattleBusSlowDeathBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if slow_death_field(ini, &mut data.slow_death, refs, field)? {
        return Ok(true);
    }
    match field {
        b"FXStartUndeath" => data.fx_start_undeath = refs.fx_list(ini)?,
        b"OCLStartUndeath" => data.ocl_start_undeath = refs.ocl(ini)?,
        b"FXHitGround" => data.fx_hit_ground = refs.fx_list(ini)?,
        b"OCLHitGround" => data.ocl_hit_ground = refs.ocl(ini)?,
        b"ThrowForce" => data.throw_force = ini.parse_real()?,
        b"PercentDamageToPassengers" => {
            data.percent_damage_to_passengers = ini.parse_percent_to_real()?
        }
        b"EmptyHulkDestructionDelay" => {
            data.empty_hulk_destruction_delay = parse_duration_unsigned_int(ini)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `BlastInfo`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BlastInfo {
    pub enabled: bool,
    /// Frames.
    pub delay: f32,
    pub scorch_delay: f32,
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub max_damage: f32,
    pub min_damage: f32,
    pub topple_speed: f32,
    pub push_force_mag: f32,
}

/// `NeutronMissileSlowDeathBehaviorModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NeutronMissileSlowDeathBehaviorModuleData {
    pub slow_death: SlowDeathBehaviorModuleData,
    /// `MAX_NEUTRON_BLASTS` blasts, read as `Blast1...` to `Blast9...`.
    pub blast_info: [BlastInfo; 9],
    pub scorch_size: f32,
    pub fx_list: Option<NameKey>,
}

/// `NeutronMissileSlowDeathBehaviorModuleData`:
/// `SlowDeathBehaviorModuleData`'s tables, then its own.
pub(crate) fn neutron_missile_slow_death_field(
    ini: &mut Ini<'_>,
    data: &mut NeutronMissileSlowDeathBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if slow_death_field(ini, &mut data.slow_death, refs, field)? {
        return Ok(true);
    }
    match field {
        b"ScorchMarkSize" => data.scorch_size = ini.parse_real()?,
        b"FXList" => data.fx_list = refs.fx_list(ini)?,
        _ => {
            let Some((&digit @ b'1'..=b'9', property)) =
                field.strip_prefix(b"Blast").and_then(<[u8]>::split_first)
            else {
                return Ok(false);
            };
            let blast = &mut data.blast_info[usize::from(digit - b'1')];
            match property {
                b"Enabled" => blast.enabled = ini.parse_bool()?,
                b"Delay" => blast.delay = parse_duration_real(ini)?,
                b"ScorchDelay" => blast.scorch_delay = parse_duration_real(ini)?,
                b"InnerRadius" => blast.inner_radius = ini.parse_real()?,
                b"OuterRadius" => blast.outer_radius = ini.parse_real()?,
                b"MaxDamage" => blast.max_damage = ini.parse_real()?,
                b"MinDamage" => blast.min_damage = ini.parse_real()?,
                b"ToppleSpeed" => blast.topple_speed = ini.parse_real()?,
                b"PushForce" => blast.push_force_mag = ini.parse_real()?,
                _ => return Ok(false),
            }
        }
    }
    Ok(true)
}
