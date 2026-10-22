// Based on EA's TransitionDamageFX.cpp and .h, DamageModule.h, BoneFXUpdate.cpp
// and .h and INI.cpp (parseFXList, parseObjectCreationList and
// parseParticleSystemTemplate); see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Damage effect module data: effects played as the body changes damage
//! state, and at bones while it stays in one.
use super::{particle_system, ModuleRefs};
use crate::fields::{
    parse_damage_type_flags, parse_duration_real, scan_or_invalid, RandomVariable,
    ALL_DAMAGE_TYPES, UNIFORM,
};
use crate::roads::BODY_DAMAGE_TYPE_NAMES;
use iron_dunes_core::name_key::NameKey;
use iron_dunes_formats::ini::{scan_real, Ini, IniErrorKind, IniResult, SEPS_COLON};

/// `DAMAGE_MODULE_MAX_FX`: effects of each kind per body damage state.
pub const DAMAGE_MODULE_MAX_FX: usize = 12;

/// The states whose effects `TransitionDamageFX`'s field names number:
/// `BODY_DAMAGED`, `BODY_REALLYDAMAGED` and `BODY_RUBBLE`, by field name
/// prefix.
const STATE_PREFIXES: [(&[u8], usize); 3] =
    [(b"Damaged", 1), (b"ReallyDamaged", 2), (b"Rubble", 3)];

/// `BoneFXUpdate`'s states, which add `BODY_PRISTINE`.
const BONE_STATE_PREFIXES: [(&[u8], usize); 4] = [
    (b"Pristine", 0),
    (b"Damaged", 1),
    (b"ReallyDamaged", 2),
    (b"Rubble", 3),
];

/// `FXLocInfo`: where an effect plays. Setting one kind of location keeps
/// the other's values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FxLocInfo {
    /// `FX_DAMAGE_LOC_TYPE_BONE`; otherwise `FX_DAMAGE_LOC_TYPE_COORD`,
    /// the default.
    pub is_bone: bool,
    pub bone_name: Vec<u8>,
    /// The bone name is a prefix, and one of its bones is picked.
    pub random_bone: bool,
    pub loc: [f32; 3],
}

/// `FXDamageFXListInfo`, `FXDamageOCLInfo` and
/// `FXDamageParticleSystemInfo`: an effect and where it plays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FxDamageInfo<T> {
    pub effect: T,
    pub loc_info: FxLocInfo,
}

/// Effects by body damage state (indexed as [`BODY_DAMAGE_TYPE_NAMES`];
/// `BODY_PRISTINE` has none) and slot.
pub type FxDamageSlots<T> = [[FxDamageInfo<T>; DAMAGE_MODULE_MAX_FX]; BODY_DAMAGE_TYPE_NAMES.len()];

/// `TransitionDamageFXModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionDamageFxModuleData {
    /// Bits indexed by [`crate::armor::DAMAGE_TYPE_NAMES`]; every bit by
    /// default.
    pub damage_fx_types: u64,
    /// FX list name keys; `None` when not found.
    pub fx_list: FxDamageSlots<Option<NameKey>>,
    pub damage_ocl_types: u64,
    /// Object creation list name keys; `None` when not found.
    pub ocl: FxDamageSlots<Option<NameKey>>,
    pub damage_particle_types: u64,
    /// Particle system names, kept as written.
    pub particle_system: FxDamageSlots<Vec<u8>>,
}

impl Default for TransitionDamageFxModuleData {
    fn default() -> Self {
        Self {
            damage_fx_types: ALL_DAMAGE_TYPES,
            fx_list: Default::default(),
            damage_ocl_types: ALL_DAMAGE_TYPES,
            ocl: Default::default(),
            damage_particle_types: ALL_DAMAGE_TYPES,
            particle_system: Default::default(),
        }
    }
}

/// The body damage state and slot a numbered effect field names, as
/// `<state><kind><1 to max>`; the tables spell the numbers without leading
/// zeros.
fn slot(
    field: &[u8],
    kind: &[u8],
    states: &[(&[u8], usize)],
    max: usize,
) -> Option<(usize, usize)> {
    states.iter().find_map(|&(prefix, state)| {
        let number = field.strip_prefix(prefix)?.strip_prefix(kind)?;
        let index = (1..=max).find(|n| number == n.to_string().as_bytes())?;
        Some((state, index - 1))
    })
}

fn transition_slot(field: &[u8], kind: &[u8]) -> Option<(usize, usize)> {
    slot(field, kind, &STATE_PREFIXES, DAMAGE_MODULE_MAX_FX)
}

/// `TransitionDamageFXModuleData`: `DamageModuleData`'s (empty) table, then
/// its own.
pub(crate) fn transition_damage_fx_field(
    ini: &mut Ini<'_>,
    data: &mut TransitionDamageFxModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"DamageFXTypes" => data.damage_fx_types = parse_damage_type_flags(ini)?,
        b"DamageOCLTypes" => data.damage_ocl_types = parse_damage_type_flags(ini)?,
        b"DamageParticleTypes" => data.damage_particle_types = parse_damage_type_flags(ini)?,
        _ => {
            if let Some((state, index)) = transition_slot(field, b"FXList") {
                let info = &mut data.fx_list[state][index];
                fx_loc_info(ini, &mut info.loc_info)?;
                expect_label(ini, b"fxlist")?;
                info.effect = refs.fx_list(ini)?;
            } else if let Some((state, index)) = transition_slot(field, b"OCL") {
                let info = &mut data.ocl[state][index];
                fx_loc_info(ini, &mut info.loc_info)?;
                expect_label(ini, b"ocl")?;
                info.effect = refs.ocl(ini)?;
            } else if let Some((state, index)) = transition_slot(field, b"ParticleSystem") {
                let info = &mut data.particle_system[state][index];
                fx_loc_info(ini, &mut info.loc_info)?;
                expect_label(ini, b"psys")?;
                info.effect = particle_system(ini)?;
            } else {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The next token, split at ':' as well, must be `label` (any case).
fn expect_label(ini: &mut Ini<'_>, label: &[u8]) -> IniResult<()> {
    if ini.token(SEPS_COLON)?.eq_ignore_ascii_case(label) {
        return Ok(());
    }
    let detail = format!("expected {}", String::from_utf8_lossy(label));
    Err(ini.error(IniErrorKind::InvalidData, detail))
}

/// `parseFXLocInfo`: `Bone:<name> RandomBone:<bool>` or
/// `Loc: X:<real> Y:<real> Z:<real>`, the labels in any case. (The
/// original's comments call the second label `BoneRandom`; the code reads
/// `RandomBone`.)
fn fx_loc_info(ini: &mut Ini<'_>, info: &mut FxLocInfo) -> IniResult<()> {
    let token = ini.token(SEPS_COLON)?;
    if token.eq_ignore_ascii_case(b"bone") {
        info.bone_name = ini.owned_token()?;
        info.is_bone = true;
        expect_label(ini, b"randombone")?;
        info.random_bone = ini.parse_bool()?;
    } else if token.eq_ignore_ascii_case(b"loc") {
        for (value, name) in info.loc.iter_mut().zip([b"X", b"Y", b"Z"]) {
            let token = ini.sub_token(name)?.to_vec();
            *value = scan_or_invalid(ini, &token, scan_real)?;
        }
        info.is_bone = false;
    } else {
        let detail = format!("unknown location {}", String::from_utf8_lossy(token));
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    }
    Ok(())
}

/// `BONE_FX_MAX_BONES`: effects of each kind per body damage state.
pub const BONE_FX_MAX_BONES: usize = 8;

/// `BoneFXListInfo`, `BoneOCLInfo` and `BoneParticleSystemInfo`: an effect,
/// the bone it plays at, whether it plays once, and its delay in frames.
/// FX lists and OCLs draw their delay from the logic random stream,
/// particle systems from the client one.
#[derive(Debug, Clone, PartialEq)]
pub struct BoneFxInfo<T> {
    pub effect: T,
    pub bone_name: Vec<u8>,
    pub only_once: bool,
    pub delay: RandomVariable,
}

impl<T: Default> Default for BoneFxInfo<T> {
    fn default() -> Self {
        Self {
            effect: T::default(),
            bone_name: Vec::new(),
            only_once: true,
            delay: RandomVariable::default(),
        }
    }
}

/// Effects by body damage state (indexed as [`BODY_DAMAGE_TYPE_NAMES`]) and
/// slot.
pub type BoneFxSlots<T> = [[BoneFxInfo<T>; BONE_FX_MAX_BONES]; BODY_DAMAGE_TYPE_NAMES.len()];

/// `BoneFXUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct BoneFxUpdateModuleData {
    /// Bits indexed by [`crate::armor::DAMAGE_TYPE_NAMES`]; every bit by
    /// default.
    pub damage_fx_types: u64,
    /// FX list name keys; `None` when not found.
    pub fx_list: BoneFxSlots<Option<NameKey>>,
    pub damage_ocl_types: u64,
    /// Object creation list name keys; `None` when not found.
    pub ocl: BoneFxSlots<Option<NameKey>>,
    pub damage_particle_types: u64,
    /// Particle system names, kept as written.
    pub particle_system: BoneFxSlots<Vec<u8>>,
}

impl Default for BoneFxUpdateModuleData {
    fn default() -> Self {
        Self {
            damage_fx_types: ALL_DAMAGE_TYPES,
            fx_list: Default::default(),
            damage_ocl_types: ALL_DAMAGE_TYPES,
            ocl: Default::default(),
            damage_particle_types: ALL_DAMAGE_TYPES,
            particle_system: Default::default(),
        }
    }
}

fn bone_slot(field: &[u8], kind: &[u8]) -> Option<(usize, usize)> {
    slot(field, kind, &BONE_STATE_PREFIXES, BONE_FX_MAX_BONES)
}

/// `BoneFXUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn bone_fx_update_field(
    ini: &mut Ini<'_>,
    data: &mut BoneFxUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"DamageFXTypes" => data.damage_fx_types = parse_damage_type_flags(ini)?,
        b"DamageOCLTypes" => data.damage_ocl_types = parse_damage_type_flags(ini)?,
        b"DamageParticleTypes" => data.damage_particle_types = parse_damage_type_flags(ini)?,
        _ => {
            if let Some((state, index)) = bone_slot(field, b"FXList") {
                let info = &mut data.fx_list[state][index];
                bone_fx_info(ini, info, b"fxlist")?;
                info.effect = refs.fx_list(ini)?;
            } else if let Some((state, index)) = bone_slot(field, b"OCL") {
                let info = &mut data.ocl[state][index];
                bone_fx_info(ini, info, b"ocl")?;
                info.effect = refs.ocl(ini)?;
            } else if let Some((state, index)) = bone_slot(field, b"ParticleSystem") {
                let info = &mut data.particle_system[state][index];
                bone_fx_info(ini, info, b"psys")?;
                info.effect = particle_system(ini)?;
            } else {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// `Bone:<name> OnlyOnce:<bool> <min> <max>` and then `label`, ahead of the
/// effect's name; labels match in any case. The two delays are durations,
/// set as a uniform range.
fn bone_fx_info<T>(ini: &mut Ini<'_>, info: &mut BoneFxInfo<T>, label: &[u8]) -> IniResult<()> {
    // `parseFXLocInfo`: only a bone is accepted.
    let token = ini.token(SEPS_COLON)?;
    if !token.eq_ignore_ascii_case(b"bone") {
        let detail = format!("unknown location {}", String::from_utf8_lossy(token));
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    }
    info.bone_name = ini.owned_token()?;
    expect_label(ini, b"onlyonce")?;
    info.only_once = ini.parse_bool()?;
    let low = parse_duration_real(ini)?;
    let high = parse_duration_real(ini)?;
    info.delay = RandomVariable {
        low,
        high,
        distribution: UNIFORM,
    };
    expect_label(ini, label)
}
