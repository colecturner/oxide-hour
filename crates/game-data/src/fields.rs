// Based on EA's INI.cpp, GameCommon.h, BaseType.h and RandomValue.cpp; see
// reference/ini.json, reference/sources.json and reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Field types and unit conversions that many block parsers share.
use crate::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_formats::ini::{
    scan_index_list, scan_real, scan_unsigned_int, Ini, IniError, IniErrorKind, IniResult, SEPS,
};

/// `PI` from BaseType.h: the `float` literal `3.14159265359f` rounds to the
/// same value as Rust's constant.
pub const PI: f32 = std::f32::consts::PI;
/// `LOGICFRAMES_PER_SECOND`.
pub const LOGICFRAMES_PER_SECOND: u32 = 30;
/// `LOGICFRAMES_PER_MSEC_REAL`: 30 / 1000 in `float`.
pub const LOGICFRAMES_PER_MSEC_REAL: f32 = LOGICFRAMES_PER_SECOND as f32 / 1000.0;
/// `SECONDS_PER_LOGICFRAME_REAL`: 1 / 30 in `float`.
pub const SECONDS_PER_LOGICFRAME_REAL: f32 = 1.0 / LOGICFRAMES_PER_SECOND as f32;
/// The `RADS_PER_DEGREE` that `parseAngleReal` computes.
pub const RADS_PER_DEGREE: f32 = PI / 180.0;

/// `ConvertDurationFromMsecsToFrames`.
pub fn duration_msecs_to_frames(msec: f32) -> f32 {
    msec * LOGICFRAMES_PER_MSEC_REAL
}

/// `ConvertVelocityInSecsToFrames`.
pub fn velocity_secs_to_frames(dist_per_sec: f32) -> f32 {
    dist_per_sec * SECONDS_PER_LOGICFRAME_REAL
}

/// `Coord3D`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Coord3D {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// `GameClientRandomVariable::DistributionTypeNames`, which
/// `GameLogicRandomVariable` shares.
pub const DISTRIBUTION_TYPE_NAMES: [&str; 6] = [
    "CONSTANT",
    "UNIFORM",
    "GAUSSIAN",
    "TRIANGULAR",
    "LOW_BIAS",
    "HIGH_BIAS",
];
/// The index of `CONSTANT` in [`DISTRIBUTION_TYPE_NAMES`].
pub const CONSTANT: usize = 0;
/// The index of `UNIFORM` in [`DISTRIBUTION_TYPE_NAMES`].
pub const UNIFORM: usize = 1;

/// `GameClientRandomVariable` / `GameLogicRandomVariable` as INI fields
/// describe them; drawing values needs the matching random stream.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RandomVariable {
    pub low: f32,
    pub high: f32,
    /// An index into [`DISTRIBUTION_TYPE_NAMES`].
    pub distribution: usize,
}

impl RandomVariable {
    pub const fn constant(value: f32) -> Self {
        Self {
            low: value,
            high: value,
            distribution: CONSTANT,
        }
    }
}

impl Default for RandomVariable {
    fn default() -> Self {
        Self::constant(0.0)
    }
}

/// `INI::scanInt`, `INI::scanReal` and the like: a token that does not
/// scan is `INI_INVALID_DATA`.
pub(crate) fn scan_or_invalid<T>(
    ini: &Ini<'_>,
    token: &[u8],
    scan: fn(&[u8]) -> Option<T>,
) -> IniResult<T> {
    scan(token).ok_or_else(|| {
        let detail = format!("cannot scan {}", String::from_utf8_lossy(token));
        ini.error(IniErrorKind::InvalidData, detail)
    })
}

/// `INI::parseCoord3D`: `X:<real> Y:<real> Z:<real>`.
pub fn parse_coord3d(ini: &mut Ini<'_>) -> IniResult<Coord3D> {
    let mut values = [0.0; 3];
    for (value, name) in values.iter_mut().zip([b"X", b"Y", b"Z"]) {
        let token = ini.sub_token(name)?.to_vec();
        *value = scan_or_invalid(ini, &token, scan_real)?;
    }
    let [x, y, z] = values;
    Ok(Coord3D { x, y, z })
}

/// `INI::parseGameClientRandomVariable` (and the logic twin): `<low>
/// <high> [distribution]`, `UNIFORM` when the name is left out. EA's name
/// table lacks its terminator, so an unknown name reads past it; as in the
/// community fix, it is an error here.
pub fn parse_random_variable(ini: &mut Ini<'_>) -> IniResult<RandomVariable> {
    let low = ini.scan_token(scan_real, SEPS)?;
    let high = ini.scan_token(scan_real, SEPS)?;
    let distribution = match ini.token_or_none(SEPS) {
        None => UNIFORM,
        Some(token) => match scan_index_list(token, &DISTRIBUTION_TYPE_NAMES) {
            Some(index) => index,
            None => {
                let detail = format!("unknown distribution {}", String::from_utf8_lossy(token));
                return Err(ini.error(IniErrorKind::InvalidData, detail));
            }
        },
    };
    Ok(RandomVariable {
        low,
        high,
        distribution,
    })
}

/// `INI::parseAngleReal`: degrees, stored as radians.
pub fn parse_angle_real(ini: &mut Ini<'_>) -> IniResult<f32> {
    Ok(ini.parse_real()? * RADS_PER_DEGREE)
}

/// `INI::parseVelocityReal`: distance per second, stored per frame.
pub fn parse_velocity_real(ini: &mut Ini<'_>) -> IniResult<f32> {
    Ok(velocity_secs_to_frames(ini.parse_real()?))
}

/// `INI::parseAngularVelocityReal`: degrees per second, stored as radians
/// per frame, multiplying by the product of the two factors.
pub fn parse_angular_velocity_real(ini: &mut Ini<'_>) -> IniResult<f32> {
    Ok(ini.parse_real()? * (SECONDS_PER_LOGICFRAME_REAL * RADS_PER_DEGREE))
}

/// `INI::parseAccelerationReal`: distance per second squared, stored per
/// frame squared, multiplying by the squared factor.
pub fn parse_acceleration_real(ini: &mut Ini<'_>) -> IniResult<f32> {
    const SEC_PER_LOGICFRAME_SQR: f32 = SECONDS_PER_LOGICFRAME_REAL * SECONDS_PER_LOGICFRAME_REAL;
    Ok(ini.parse_real()? * SEC_PER_LOGICFRAME_SQR)
}

/// `INI::parsePositiveNonZeroReal`: a value not above zero is
/// `INI_INVALID_DATA`.
pub fn parse_positive_non_zero_real(ini: &mut Ini<'_>) -> IniResult<f32> {
    let value = ini.parse_real()?;
    if value <= 0.0 {
        return Err(ini.error(
            IniErrorKind::InvalidData,
            format!("{value} is not above zero"),
        ));
    }
    Ok(value)
}

/// `INI::parseDurationReal`: milliseconds, stored as fractional frames.
pub fn parse_duration_real(ini: &mut Ini<'_>) -> IniResult<f32> {
    Ok(duration_msecs_to_frames(ini.parse_real()?))
}

/// `INI::parseDurationUnsignedInt`: unsigned milliseconds, stored as whole
/// frames rounded up.
pub fn parse_duration_unsigned_int(ini: &mut Ini<'_>) -> IniResult<u32> {
    let msec = ini.scan_token(scan_unsigned_int, SEPS)?;
    Ok(duration_msecs_to_frames(msec as f32).ceil() as u32)
}

/// `INI::scanLookupList` on the next token: the value paired with a name
/// matching in any case; an unknown name is `INI_INVALID_DATA`.
pub fn parse_lookup_list<T: Copy>(ini: &mut Ini<'_>, list: &[(&str, T)]) -> IniResult<T> {
    let token = ini.token(SEPS)?;
    match list
        .iter()
        .find(|(name, _)| name.as_bytes().eq_ignore_ascii_case(token))
    {
        Some(&(_, value)) => Ok(value),
        None => {
            let detail = format!("unknown name {}", String::from_utf8_lossy(token));
            Err(ini.error(IniErrorKind::InvalidData, detail))
        }
    }
}

/// `Coord2D`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Coord2D {
    pub x: f32,
    pub y: f32,
}

/// `INI::parseCoord2D`: `X:<real> Y:<real>`.
pub fn parse_coord2d(ini: &mut Ini<'_>) -> IniResult<Coord2D> {
    let mut values = [0.0; 2];
    for (value, name) in values.iter_mut().zip([b"X", b"Y"]) {
        let token = ini.sub_token(name)?.to_vec();
        *value = scan_or_invalid(ini, &token, scan_real)?;
    }
    let [x, y] = values;
    Ok(Coord2D { x, y })
}

/// `INI::parseBitString32`: [`parse_bit_flags`] on a 32-bit field.
pub fn parse_bit_string32(ini: &mut Ini<'_>, names: &[&str], bits: &mut u32) -> IniResult<()> {
    let mut wide = u128::from(*bits);
    parse_bit_flags(ini, names, &mut wide)?;
    *bits = wide as u32;
    Ok(())
}

/// `BitFlags::parse` (and `INI::parseBitString32`): every remaining token
/// names a bit in `names`. Plain names replace the bits, `+NAME` and
/// `-NAME` set and clear them, and `NONE` (any case) clears all and stops;
/// mixing plain names with `+`/`-`, or `NONE` after either, is
/// `INI_INVALID_NAME_LIST`, which like every INI error code is
/// `ERROR_BAD_INI` and is reported as invalid data. No tokens leave the
/// bits unchanged.
pub fn parse_bit_flags(ini: &mut Ini<'_>, names: &[&str], bits: &mut u128) -> IniResult<()> {
    let (mut found_normal, mut found_add_or_sub) = (false, false);
    while let Some(token) = ini.token_or_none(SEPS) {
        let token = token.to_vec();
        let mixed = |ini: &Ini<'_>| {
            ini.error(
                IniErrorKind::InvalidData,
                "mixed plain and +/- names in a bit list",
            )
        };
        if token.eq_ignore_ascii_case(b"NONE") {
            if found_normal || found_add_or_sub {
                return Err(mixed(ini));
            }
            *bits = 0;
            break;
        }
        let (op, name) = match token[0] {
            b'+' | b'-' => (Some(token[0]), &token[1..]),
            _ => (None, &token[..]),
        };
        if (op.is_some() && found_normal) || (op.is_none() && found_add_or_sub) {
            return Err(mixed(ini));
        }
        let Some(index) = scan_index_list(name, names) else {
            let detail = format!("unknown name {}", String::from_utf8_lossy(name));
            return Err(ini.error(IniErrorKind::InvalidData, detail));
        };
        match op {
            Some(b'+') => *bits |= 1 << index,
            Some(_) => *bits &= !(1 << index),
            None => {
                if !found_normal {
                    *bits = 0;
                }
                *bits |= 1 << index;
            }
        }
        found_add_or_sub |= op.is_some();
        found_normal |= op.is_none();
    }
    Ok(())
}

/// `INI::parseVeterancyLevelFlags` and `INI::parseDeathTypeFlags`: at least
/// one token, starting from every bit set; `ALL` and `NONE` (any case) set
/// or clear every bit, `+NAME` and `-NAME` change one, and anything else
/// is `INI_UNKNOWN_TOKEN`.
pub fn parse_all_or_none_flags(ini: &mut Ini<'_>, names: &[&str]) -> IniResult<u32> {
    all_or_none_flags(ini, names, u32::MAX.into()).map(|flags| flags as u32)
}

/// `INI::parseDamageTypeFlags`: as [`parse_all_or_none_flags`] over one bit
/// per damage type. An unknown `+` or `-` name makes the original's
/// `std::bitset` throw, which the field reader reports.
pub fn parse_damage_type_flags(ini: &mut Ini<'_>) -> IniResult<u64> {
    all_or_none_flags(ini, &DAMAGE_TYPE_NAMES, ALL_DAMAGE_TYPES)
}

/// Every damage type bit (`DAMAGE_TYPE_FLAGS_ALL`).
pub const ALL_DAMAGE_TYPES: u64 = (1 << DAMAGE_TYPE_NAMES.len()) - 1;

fn all_or_none_flags(ini: &mut Ini<'_>, names: &[&str], all: u64) -> IniResult<u64> {
    let mut flags = all;
    let mut token = Some(ini.token(SEPS)?.to_vec());
    while let Some(word) = token {
        if word.eq_ignore_ascii_case(b"ALL") {
            flags = all;
        } else if word.eq_ignore_ascii_case(b"NONE") {
            flags = 0;
        } else if let Some((&op @ (b'+' | b'-'), name)) = word.split_first() {
            let Some(index) = scan_index_list(name, names) else {
                let detail = format!("unknown name {}", String::from_utf8_lossy(name));
                return Err(ini.error(IniErrorKind::InvalidData, detail));
            };
            if op == b'+' {
                flags |= 1 << index;
            } else {
                flags &= !(1 << index);
            }
        } else {
            let detail = format!("unknown flag {}", String::from_utf8_lossy(&word));
            return Err(ini.error(IniErrorKind::UnknownToken, detail));
        }
        token = ini.token_or_none(SEPS).map(<[u8]>::to_vec);
    }
    Ok(flags)
}

/// `INI::parseBitInInt32`: `Yes` sets `mask` in `bits`, `No` clears it.
pub fn parse_bit_in_int32(ini: &mut Ini<'_>, mask: u32, bits: &mut u32) -> IniResult<()> {
    if ini.parse_bool()? {
        *bits |= mask;
    } else {
        *bits &= !mask;
    }
    Ok(())
}

/// An invalid data error at the current line.
pub(crate) fn invalid(ini: &Ini<'_>, detail: impl Into<String>) -> IniError {
    ini.error(IniErrorKind::InvalidData, detail)
}

/// `INI::parseAudioEventRTS`: `NoSound` (any case) leaves the event's name
/// as it was. The audio lookup it then makes keys nothing.
pub fn parse_audio_event_rts(ini: &mut Ini<'_>, event: &mut Vec<u8>) -> IniResult<()> {
    let token = ini.token(SEPS)?;
    if !token.eq_ignore_ascii_case(b"NoSound") {
        *event = token.to_vec();
    }
    Ok(())
}

/// `INI::parseAsciiStringVectorAppend`: the rest of the line's tokens, added
/// to the list.
pub fn parse_ascii_string_vector_append(ini: &mut Ini<'_>, list: &mut Vec<Vec<u8>>) {
    while let Some(token) = ini.token_or_none(SEPS) {
        list.push(token.to_vec());
    }
}
