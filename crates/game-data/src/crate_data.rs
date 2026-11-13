// Based on EA's CrateSystem.cpp and .h and INICrate.cpp; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `CrateTemplate`: when a dying object leaves a crate, and which, read
//! from `CrateData` blocks.
use crate::module::kind_of;
use crate::player_template::VETERANCY_NAMES;
use crate::science::{scan_science, ScienceStore, ScienceType, SCIENCE_INVALID};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_formats::ini::{scan_real, FieldParser, Ini, IniErrorKind, IniResult};

/// The template new `CrateData` blocks copy once it is defined.
pub const DEFAULT_CRATE: &[u8] = b"DefaultCrate";

/// `crateCreationEntry`: one crate object and its chance.
#[derive(Debug, Clone, PartialEq)]
pub struct CrateCreationEntry {
    pub crate_name: Vec<u8>,
    pub crate_chance: f32,
}

/// `CrateTemplate`.
#[derive(Debug, Clone, PartialEq)]
pub struct CrateTemplate {
    pub name: Vec<u8>,
    pub creation_chance: f32,
    /// An index into [`VETERANCY_NAMES`]; `None` is `LEVEL_INVALID`, the
    /// default.
    pub veterancy_level: Option<usize>,
    /// `KilledByType`: bits indexed by [`crate::thing::KIND_OF_NAMES`].
    pub killed_by_type_kind_of: u128,
    pub killer_science: ScienceType,
    /// `CrateObject` lines, in order.
    pub possible_crates: Vec<CrateCreationEntry>,
    pub is_owned_by_maker: bool,
}

impl Default for CrateTemplate {
    fn default() -> Self {
        Self {
            name: Vec::new(),
            creation_chance: 0.0,
            veterancy_level: None,
            killed_by_type_kind_of: 0,
            killer_science: SCIENCE_INVALID,
            possible_crates: Vec::new(),
            is_owned_by_maker: false,
        }
    }
}

/// `CrateSystem`, in definition order.
#[derive(Debug, Default)]
pub struct CrateSystem {
    pub templates: Vec<CrateTemplate>,
}

impl CrateSystem {
    /// `findCrateTemplate`: names match with case.
    pub fn find(&self, name: &[u8]) -> Option<&CrateTemplate> {
        self.templates.iter().find(|template| template.name == name)
    }
}

struct Parse<'s> {
    template: &'s mut CrateTemplate,
    sciences: &'s ScienceStore,
    name_keys: &'s mut NameKeyGenerator,
}

type P<'s> = Parse<'s>;
field!(
    creation_chance,
    P<'_>,
    template.creation_chance,
    Ini::parse_real
);
field!(
    owned_by_maker,
    P<'_>,
    template.is_owned_by_maker,
    Ini::parse_bool
);

fn veterancy_level(ini: &mut Ini<'_>, parse: &mut P<'_>) -> IniResult<()> {
    parse.template.veterancy_level = Some(ini.parse_index_list(&VETERANCY_NAMES)?);
    Ok(())
}

fn killed_by_type(ini: &mut Ini<'_>, parse: &mut P<'_>) -> IniResult<()> {
    kind_of(ini, &mut parse.template.killed_by_type_kind_of)
}

/// `INI::parseScience`: keyed, then required to name a science.
fn killer_science(ini: &mut Ini<'_>, parse: &mut P<'_>) -> IniResult<()> {
    let token = ini.owned_token()?;
    parse.template.killer_science = scan_science(ini, &token, parse.sciences, parse.name_keys)?;
    Ok(())
}

/// `CrateTemplate::parseCrateCreationEntry`: `<crate> <chance>`, the chance
/// read with `sscanf("%f")`.
fn crate_object(ini: &mut Ini<'_>, parse: &mut P<'_>) -> IniResult<()> {
    let crate_name = ini.owned_token()?;
    let token = ini.owned_token()?;
    let Some(crate_chance) = scan_real(&token) else {
        let detail = format!("bad crate chance {}", String::from_utf8_lossy(&token));
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    };
    parse.template.possible_crates.push(CrateCreationEntry {
        crate_name,
        crate_chance,
    });
    Ok(())
}

/// `CrateSystem::parseCrateTemplateDefinition`. A new name copies
/// `DefaultCrate` when that exists and is stored before its block is read,
/// so a failed block keeps the fields read so far. A name already defined
/// is read again into the same template (the original crashes there in
/// debug builds only). Names are not keyed.
///
/// A map's `INI_LOAD_CREATE_OVERRIDES` of a defined name reads into
/// `newCrateTemplateOverride`'s copy of the final override chained behind
/// it, which `findCrateTemplate` returns
/// (`reference/ea-CrateSystem.cpp:90-163`). The system is loaded afresh
/// for each game, where `CrateSystem::reset` drops the overrides, so the
/// block is read into the stored template in place. A map's new name is
/// stored as any other.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    system: &mut CrateSystem,
    sciences: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.owned_token()?;
    let index = match system
        .templates
        .iter()
        .position(|template| template.name == name)
    {
        Some(index) => index,
        None => {
            let mut template = system.find(DEFAULT_CRATE).cloned().unwrap_or_default();
            template.name = name;
            system.templates.push(template);
            system.templates.len() - 1
        }
    };
    let mut parse = Parse {
        template: &mut system.templates[index],
        sciences,
        name_keys,
    };
    let fields: &[(&[u8], FieldParser<P<'_>>)] = &[
        (b"CreationChance", creation_chance),
        (b"VeterancyLevel", veterancy_level),
        (b"KilledByType", killed_by_type),
        (b"CrateObject", crate_object),
        (b"KillerScience", killer_science),
        (b"OwnedByMaker", owned_by_maker),
    ];
    ini.init_from_ini(&mut parse, fields)
}
