// Based on EA's Armor.cpp, Damage.cpp and Damage.h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Armor` blocks: per-damage-type damage multipliers.
use iron_dunes_core::name_key::{NameKey, NameKeyGenerator};
use iron_dunes_formats::ini::{
    scan_index_list, scan_percent_to_real, Ini, IniErrorKind, IniResult, SEPS,
};
use std::collections::BTreeMap;

/// `DamageTypeFlags::s_bitNameList`, in `DamageType` order.
pub const DAMAGE_TYPE_NAMES: [&str; 38] = [
    "EXPLOSION",
    "CRUSH",
    "ARMOR_PIERCING",
    "SMALL_ARMS",
    "GATTLING",
    "RADIATION",
    "FLAME",
    "LASER",
    "SNIPER",
    "POISON",
    "HEALING",
    "UNRESISTABLE",
    "WATER",
    "DEPLOY",
    "SURRENDER",
    "HACK",
    "KILL_PILOT",
    "PENALTY",
    "FALLING",
    "MELEE",
    "DISARM",
    "HAZARD_CLEANUP",
    "PARTICLE_BEAM",
    "TOPPLING",
    "INFANTRY_MISSILE",
    "AURORA_BOMB",
    "LAND_MINE",
    "JET_MISSILES",
    "STEALTHJET_MISSILES",
    "MOLOTOV_COCKTAIL",
    "COMANCHE_VULCAN",
    "SUBDUAL_MISSILE",
    "SUBDUAL_VEHICLE",
    "SUBDUAL_BUILDING",
    "SUBDUAL_UNRESISTABLE",
    "MICROWAVE",
    "KILL_GARRISONED",
    "STATUS",
];

/// `TheDeathNames`, in `DeathType` order.
pub const DEATH_NAMES: [&str; 21] = [
    "NORMAL",
    "NONE",
    "CRUSHED",
    "BURNED",
    "EXPLODED",
    "POISONED",
    "TOPPLED",
    "FLOODED",
    "SUICIDED",
    "LASERED",
    "DETONATED",
    "SPLATTED",
    "POISONED_BETA",
    "EXTRA_2",
    "EXTRA_3",
    "EXTRA_4",
    "EXTRA_5",
    "EXTRA_6",
    "EXTRA_7",
    "EXTRA_8",
    "POISONED_GAMMA",
];

/// `DamageTypeFlags::getSingleBitFromName`: case-insensitive.
pub fn damage_type_from_name(name: &[u8]) -> Option<usize> {
    scan_index_list(name, &DAMAGE_TYPE_NAMES)
}

/// `ArmorTemplate`.
#[derive(Debug, Clone, PartialEq)]
pub struct ArmorTemplate {
    pub damage_coefficient: [f32; DAMAGE_TYPE_NAMES.len()],
}

impl Default for ArmorTemplate {
    /// `ArmorTemplate::clear`: every type at 100%.
    fn default() -> Self {
        Self {
            damage_coefficient: [1.0; DAMAGE_TYPE_NAMES.len()],
        }
    }
}

/// `ArmorStore`, keyed by the name key of the armor's name.
#[derive(Debug, Clone, Default)]
pub struct ArmorStore {
    pub templates: BTreeMap<NameKey, ArmorTemplate>,
}

/// `ArmorTemplate::parseArmorCoefficients`: `Armor = <type> <percent>`,
/// where `Default` sets every type. EA's field table lacks its terminator
/// and an unknown damage name writes before the array; as in the community
/// fix, an unknown field or damage name is an error here.
fn parse_coefficient(ini: &mut Ini<'_>, armor: &mut ArmorTemplate) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let percent = ini.scan_token(scan_percent_to_real, SEPS)?;
    if name.eq_ignore_ascii_case(b"Default") {
        armor.damage_coefficient = [percent; DAMAGE_TYPE_NAMES.len()];
        return Ok(());
    }
    let Some(index) = damage_type_from_name(&name) else {
        let detail = format!("unknown damage type {}", String::from_utf8_lossy(&name));
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    };
    armor.damage_coefficient[index] = percent;
    Ok(())
}

/// `ArmorStore::parseArmorDefinition`: redefining an armor starts it over.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut ArmorStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let key = name_keys.name_to_key(ini.token(SEPS)?);
    let armor = store.templates.entry(key).or_default();
    *armor = ArmorTemplate::default();
    ini.init_from_ini(armor, &[(b"Armor", parse_coefficient)])
}
