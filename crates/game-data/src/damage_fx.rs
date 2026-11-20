// Based on EA's DamageFX.cpp and DamageFX.h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `DamageFX` and `DamageFXStore`: the effects a unit shows when damaged,
//! per damage type and attacker veterancy, read from `DamageFX` blocks.
use crate::armor::{damage_type_from_name, DAMAGE_TYPE_NAMES};
use crate::fields::parse_duration_unsigned_int;
use crate::fx_list::FxListStore;
use crate::player_template::VETERANCY_NAMES;
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult, SEPS};
use std::collections::BTreeMap;

/// `DamageFX::DFX`: the effects for one damage type and veterancy level.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Dfx {
    /// Damage at or above this uses the major effect.
    pub amount_for_major_fx: f32,
    pub major_fx: Option<NameKey>,
    pub minor_fx: Option<NameKey>,
    /// Frames.
    pub throttle_time: u32,
}

/// `DamageFX`: one [`Dfx`] per damage type and veterancy level.
#[derive(Debug, Clone, PartialEq)]
pub struct DamageFx {
    pub dfx: [[Dfx; VETERANCY_NAMES.len()]; DAMAGE_TYPE_NAMES.len()],
}

impl Default for DamageFx {
    fn default() -> Self {
        Self {
            dfx: [[Dfx::default(); VETERANCY_NAMES.len()]; DAMAGE_TYPE_NAMES.len()],
        }
    }
}

/// `DamageFXStore`, keyed by the name key of the definition's name.
#[derive(Debug, Default)]
pub struct DamageFxStore {
    pub damage_fxs: BTreeMap<NameKey, DamageFx>,
}

struct Parse<'s> {
    damage_fx: &'s mut DamageFx,
    fx_lists: &'s FxListStore,
    name_keys: &'s mut NameKeyGenerator,
}

/// `parseCommonStuff`: for the `Veterancy` fields a level name, then a
/// damage type or `Default` (any case) for every type. EA reads an unknown
/// damage type as -1 and writes before the array; the community tree and
/// the port report invalid data.
fn targets(
    ini: &mut Ini<'_>,
    veterancy: bool,
) -> IniResult<(
    std::ops::RangeInclusive<usize>,
    std::ops::RangeInclusive<usize>,
)> {
    let levels = if veterancy {
        let level = ini.parse_index_list(&VETERANCY_NAMES)?;
        level..=level
    } else {
        0..=VETERANCY_NAMES.len() - 1
    };
    let name = ini.token(SEPS)?;
    let types = if name.eq_ignore_ascii_case(b"Default") {
        0..=DAMAGE_TYPE_NAMES.len() - 1
    } else {
        let Some(index) = damage_type_from_name(name) else {
            let detail = format!("unknown damage type {}", String::from_utf8_lossy(name));
            return Err(ini.error(IniErrorKind::InvalidData, detail));
        };
        index..=index
    };
    Ok((types, levels))
}

/// Reads the targets and a value, then sets that value in every target.
fn set<V: Copy>(
    ini: &mut Ini<'_>,
    parse: &mut Parse<'_>,
    veterancy: bool,
    value: fn(&mut Ini<'_>, &mut Parse<'_>) -> IniResult<V>,
    field: fn(&mut Dfx) -> &mut V,
) -> IniResult<()> {
    let (types, levels) = targets(ini, veterancy)?;
    let value = value(ini, parse)?;
    for damage_type in types {
        for level in levels.clone() {
            *field(&mut parse.damage_fx.dfx[damage_type][level]) = value;
        }
    }
    Ok(())
}

fn amount(ini: &mut Ini<'_>, _: &mut Parse<'_>) -> IniResult<f32> {
    ini.parse_real()
}

/// `INI::parseFXList`: keyed like every FX lookup; `None` is no list.
fn fx_list(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<Option<NameKey>> {
    let name = ini.token(SEPS)?;
    Ok(parse.fx_lists.find(name, parse.name_keys))
}

fn time(ini: &mut Ini<'_>, _: &mut Parse<'_>) -> IniResult<u32> {
    parse_duration_unsigned_int(ini)
}

/// One field parser per field and veterancy variant.
macro_rules! dfx_fields {
    ($($name:ident: $vet:literal, $value:ident, $field:ident;)+) => {
        $(fn $name(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
            set(ini, parse, $vet, $value, |dfx| &mut dfx.$field)
        })+
    };
}

dfx_fields! {
    amount_all: false, amount, amount_for_major_fx;
    major_all: false, fx_list, major_fx;
    minor_all: false, fx_list, minor_fx;
    time_all: false, time, throttle_time;
    amount_vet: true, amount, amount_for_major_fx;
    major_vet: true, fx_list, major_fx;
    minor_vet: true, fx_list, minor_fx;
    time_vet: true, time, throttle_time;
}

/// `DamageFXStore::parseDamageFXDefinition`: the name is keyed and its
/// entry created or cleared before the block is read, so a failed block
/// keeps the lines read so far. Map overrides take the same path.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut DamageFxStore,
    fx_lists: &FxListStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.token(SEPS)?;
    let key = name_keys.name_to_key(name);
    let damage_fx = store.damage_fxs.entry(key).or_default();
    *damage_fx = DamageFx::default();
    let mut parse = Parse {
        damage_fx,
        fx_lists,
        name_keys,
    };
    let fields: &[(&[u8], FieldParser<Parse<'_>>)] = &[
        (b"AmountForMajorFX", amount_all),
        (b"MajorFX", major_all),
        (b"MinorFX", minor_all),
        (b"ThrottleTime", time_all),
        (b"VeterancyAmountForMajorFX", amount_vet),
        (b"VeterancyMajorFX", major_vet),
        (b"VeterancyMinorFX", minor_vet),
        (b"VeterancyThrottleTime", time_vet),
    ];
    ini.init_from_ini(&mut parse, fields)
}
